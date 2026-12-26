// SPDX-License-Identifier: Apache-2.0

//! DRM/KMS backend: sash-wm directly on the hardware, started from a text console (or
//! with `--backend drm`).
//!
//! - Session: libseat (logind or seatd) opens the GPU and input devices; Ctrl+Alt+Fn
//!   switch VTs through it before any keybind sees the keys (seat.rs).
//! - One GPU (udev's primary GPU); every connected connector is a head (multi-monitor
//!   M2, heads.rs): its own CRTC, mode, output, pacing, cursor plane, flip watchdog and
//!   night light ramp. Connectors are taken by connector id; the first is the primary.
//!   Each head's mode follows the M9 rule (mode.rs); every candidate is validated with
//!   an atomic TEST_ONLY commit of its own and, with several heads, one combined
//!   TEST_ONLY commit of every head together, before anything is committed. The device
//!   is opened without disabling outputs, so if no mode of any head passes the display
//!   is left untouched; a head none of whose modes pass beside the others stays dark.
//! - GBM + EGL + GLES render into one Smithay `DrmCompositor` per head, which uses
//!   atomic modesetting when the driver has it and puts the cursor on the head's
//!   hardware cursor plane when it fits (else it is drawn with everything else). The
//!   cursor is drawn only on the head under the pointer.
//! - Pacing (pacing.rs), per head: render only after the head's previous page flip
//!   completed; frame callbacks and presentation-time feedback when a flip completes;
//!   capped at the refresh rate when flips are not paced by vblank.
//! - Start: the first frame goes straight onto the display as it was found when that is
//!   safe, else every output is turned off first (takeover.rs). It waits a moment for the
//!   shell, and the input devices are opened after it (startup.rs); the login screen's
//!   before it.
//! - A start behind the login screen (waiting.rs, handover.rs): everything that needs no
//!   display is done while its last picture is still up; the heads are made once our
//!   session is in front. The login screen's own end: `greeter.rs`, `login_is_over`.
//! - Session pause and resume (session.rs): stop rendering, give up input and the
//!   device; take them back, reset the device state, redraw every head.
//! - Input (input.rs): libinput with fixed defaults; the keymap follows XKB_DEFAULT_*.
//! - Renderer recovery (recovery.rs) is for the device: one renderer serves every
//!   head, so a rebuild resets every head's buffers; each head has its own watchdog.
//!
//! Hotplug (multi-monitor M3): on udev change events of the device (merged, input first
//! after a resume; recheck.rs) every connector is probed again (heads.rs decides). A new
//! display gets a head and an output (its workspaces come back if it had some); a head
//! whose display is gone is removed while another head is lit (its workspaces move to
//! the primary). The last lit head is kept as before: disconnected, rendering stops
//! (windows stay); connected again, the CRTC is cleared and the next frame is a full
//! modeset, at the same mode if the display still offers it, else at the one mode.rs
//! chooses.
//!
//! Screen off for idleness (idle.rs; owner, 2026-12-16): every head's CRTC is turned off
//! and rendering stops as for a pulled cable (no frames, no frame callbacks, the flip
//! watchdog and renderer recovery quiet); the next input turns them on with a full
//! modeset, as a reconnect does. Coming back to the session from another VT counts as
//! input.

mod guard;
mod heads;
mod input;
mod mode;
mod pacing;
mod recheck;
mod session;
mod startup;
mod takeover;
mod taking;
mod waiting;

use std::{
    cell::{Cell, RefCell, RefMut},
    collections::BTreeMap,
    error::Error,
    path::{Path, PathBuf},
    rc::{Rc, Weak},
    time::{Duration, Instant},
};

use smithay::{
    backend::{
        allocator::{
            Fourcc,
            gbm::{GbmAllocator, GbmBufferFlags, GbmDevice},
        },
        drm::{
            DrmDevice, DrmDeviceFd, DrmError, DrmEvent, DrmEventMetadata, DrmEventTime, DrmSurface,
            compositor::{DrmCompositor, FrameError, FrameFlags, PrimaryPlaneElement},
            exporter::gbm::GbmFramebufferExporter,
        },
        egl::{EGLContext, EGLDisplay, context::ContextPriority},
        input::InputEvent,
        libinput::{LibinputInputBackend, LibinputSessionInterface},
        renderer::{ImportDma, element::memory::MemoryRenderBuffer, gles::GlesRenderer},
        session::{
            Event as SessionEvent, Session,
            libseat::{LibSeatSession, LibSeatSessionNotifier},
        },
        udev::{UdevBackend, UdevEvent, all_gpus, primary_gpu},
    },
    desktop::utils::{
        OutputPresentationFeedback, surface_primary_scanout_output,
        take_presentation_feedback_surface_tree,
    },
    output::Output,
    reexports::{
        calloop::{
            Dispatcher, EventLoop, LoopHandle,
            ping::PingSource,
            timer::{TimeoutAction, Timer},
        },
        drm::control::{Device as ControlDevice, Mode, ModeFlags, ModeTypeFlags, connector, crtc},
        input::Libinput,
        rustix::fs::OFlags,
        wayland_protocols::wp::presentation_time::server::wp_presentation_feedback,
    },
    utils::{Clock, DeviceFd, Monotonic},
    wayland::presentation::Refresh,
};

use self::{
    guard::Guard,
    mode::{ConnectorInfo, ModeInfo},
    pacing::{Next, Pacer},
    session::{SessionTracker, Step},
    startup::Startup,
    takeover::{Found, Ours, Plane, Start},
    taking::{FirstFlip, Taken},
    waiting::Turn,
};
use super::recovery::{self, Failure, Recovery, Watchdog};
#[cfg(debug_assertions)]
use super::recovery::{Faults, Injected};
use crate::{
    display_mode::{Change, ModeName},
    dmabuf,
    keybinds::Modifier,
    output, render,
    server::Server,
    state::Sash,
};

#[cfg(debug_assertions)]
pub use self::mode::ModeRequest;
pub use self::{mode::physical_size_known, startup::Picture};
#[cfg(test)]
pub use taking::tell;

/// Start options of the DRM backend.
#[derive(Debug, Default)]
pub struct Options {
    /// Start in the modes kept in the settings file (never read by the login screen).
    pub kept_modes: bool,
    /// Debug builds: `--mode WxH@R` instead of the selection rule (the primary only).
    #[cfg(debug_assertions)]
    pub mode: Option<ModeRequest>,
}

/// Keybind modifier on real hardware.
pub const MODIFIER: Modifier = Modifier::Super;

type Compositor = DrmCompositor<
    GbmAllocator<DrmDeviceFd>,
    GbmFramebufferExporter<DrmDeviceFd>,
    Option<OutputPresentationFeedback>,
    DrmDeviceFd,
>;

/// The device: what every head shares.
struct Drm {
    /// Open while the backend runs; the input devices are opened through it.
    session: LibSeatSession,
    seat: String,
    device: DrmDevice,
    /// For the compositors of heads added later (hotplug).
    gbm: GbmDevice<DrmDeviceFd>,
    /// The displays driven, by connector id (the first one at startup is the primary).
    heads: Vec<Head>,
    renderer: GlesRenderer,
    /// None until the input devices are opened, after the first frame (startup.rs).
    libinput: Option<Libinput>,
    startup: Startup,
    /// The first frame on a display taken over without a reset (takeover.rs, taking.rs).
    first: FirstFlip,
    /// Ends sash-wm if it hangs before its keyboard works (guard.rs).
    guard: Option<Guard>,
    /// The start's timer is over (`arm_hold`): the event loop has drawn, or tried to.
    hold_over: bool,
    options: Options,
    /// Our session is not in front yet, and there are no heads (waiting.rs).
    waiting: Option<Waiting>,
    /// The displays found at the start, for the heads made after waiting.
    planned: Vec<Planned>,
    tracker: SessionTracker,
    devices: input::Devices<smithay::reexports::input::Device>,
    arrow: MemoryRenderBuffer,
    /// When the connectors are re-checked after udev events (merged, input first).
    recheck: recheck::Recheck,
    /// Frames whose page flip was refused because DRM master was already gone (the
    /// session pausing), since the last session event.
    flips_refused: u64,
    /// Timing points since the last resume (recorder and debug log only).
    resume: Option<ResumeTrace>,
    /// Renderer recovery (CLAUDE.md): the failure episode, an armed retry timer, and
    /// the EGL display a rebuilt renderer is made on.
    recovery: Recovery,
    retry_armed: bool,
    egl_display: EGLDisplay,
    /// The driver takes combined TEST_ONLY commits of several heads (checked once with
    /// one head; false: each head is tested on its own only, logged).
    combined_tests: bool,
    /// Debug builds: injected renderer faults (SASH_DEBUG_FAIL_SWAPS and friends).
    #[cfg(debug_assertions)]
    render_faults: Faults,
    /// For timers that call back into the backend.
    this: Weak<RefCell<Drm>>,
    /// Debug builds: test commits made to fail (fault injection).
    #[cfg(debug_assertions)]
    faults: mode::ModeFaults,
}

/// What the start goes on with once the display is ours.
struct Waiting {
    /// One per planned head, in the same order; then those of displays that went.
    outputs: Vec<Output>,
    /// The display under the login screen's picture (takeover.rs, `handed_over`), and when.
    before: Option<(Found, Duration)>,
    turn: Turn,
    /// The timer that asks for DRM master again is armed.
    asking: bool,
    /// The device changed meanwhile: the connectors are checked once it is ours. (logind
    /// causes such an event on every VT switch, so it says nothing by itself.)
    recheck: bool,
    /// It could not be taken as planned: everything is turned off first (taking.rs).
    reset: bool,
}

/// How long the first page flip onto the login screen's picture may take before the
/// display is turned off and on after all (PROPOSAL; sash-dm waits 2 s for the desktop).
const FIRST_FLIP: Duration = Duration::from_millis(500);

/// One display: a connector, its CRTC (in the compositor) and its output.
struct Head {
    connector: connector::Handle,
    /// The connector's name ("HDMI-A-1"), the output's name.
    name: String,
    mode: Mode,
    compositor: Compositor,
    output: Output,
    pacer: Pacer,
    /// Duration of one refresh at the chosen mode.
    refresh: Duration,
    /// The frame waiting for its page flip: how long it took to render, and since when
    /// input it shows was waiting.
    queued: Option<QueuedFrame>,
    /// Frame callbacks for an empty frame are scheduled.
    idle_callbacks: Rc<Cell<bool>>,
    /// A timer for the refresh-rate cap is armed (unpaced flips).
    cap_timer: bool,
    /// The connector came back: the next frame is a full modeset.
    modeset_pending: bool,
    /// The screen was turned off with a frame waiting for its flip: the CRTC goes off
    /// when that flip completes (an atomic modeset now would be refused as busy).
    blank_after_flip: bool,
    /// The modes Settings may choose (display_mode.rs), with their timings.
    offered: Vec<(ModeName, Mode)>,
    /// A revert asked for while the session was paused or the display off: applied
    /// when they come back.
    revert_pending: Option<Mode>,
    /// The flip watchdog (recovery.rs) and whether its timer is armed.
    watchdog: Watchdog,
    watchdog_armed: bool,
    /// Night light (night_light.rs): the CRTC's gamma ramp.
    gamma: Gamma,
    /// The physical size of the display it was set up for (a re-check compares it).
    size_mm: (u32, u32),
}

/// Night light on the CRTC's gamma ramp. Smithay's commits never touch the ramp, so it
/// stays until set again: sash-wm sets its own at startup (daylight clears one an
/// earlier program left), after a resume and after every modeset, and daylight again
/// when the session pauses and when sash-wm exits. A ramp is set only between page
/// flips (deferred to the next completed flip while one is pending) and never draws a
/// frame.
#[derive(Default)]
struct Gamma {
    /// The temperature wanted (None: daylight).
    wanted: Option<u32>,
    /// The software brightness wanted (brightness.rs; None: 100, no dimming).
    dim: Option<u8>,
    /// What the CRTC holds (None: not known; set at the next chance).
    applied: Option<Look>,
    /// The CRTC's ramp size, read once per modeset (None: not read yet).
    size: Option<usize>,
    /// The driver refused this value: not tried again until the value changes, a
    /// resume or a modeset.
    refused: Option<Look>,
}

/// What a ramp holds: the temperature (None: daylight) and the brightness (None: 100).
type Look = (Option<u32>, Option<u8>);

impl Gamma {
    fn look(&self) -> Look {
        (self.wanted, self.dim)
    }
}

impl Gamma {
    /// After a resume or a modeset: the ramp is unknown, read and set again.
    fn reset(&mut self) {
        self.applied = None;
        self.size = None;
        self.refused = None;
    }
}

/// What to do about the ramp.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GammaStep {
    /// The CRTC has it, or the driver refused it: nothing.
    Nothing,
    /// A page flip is pending, the session is paused or the display is gone: later.
    Wait,
    Set,
}

fn gamma_step(gamma: &Gamma, busy: bool) -> GammaStep {
    if gamma.applied == Some(gamma.look()) || gamma.refused == Some(gamma.look()) {
        GammaStep::Nothing
    } else if busy {
        GammaStep::Wait
    } else {
        GammaStep::Set
    }
}

impl Drop for Drm {
    /// sash-wm exits (also after giving up on the renderer): daylight back on every
    /// CRTC while sash-wm still holds the device.
    fn drop(&mut self) {
        if !self.tracker.is_paused() {
            for h in 0..self.heads.len() {
                self.restore_gamma(h);
            }
        }
    }
}

/// The firsts after a resume, for timing points (recorder and debug log only).
struct ResumeTrace {
    at: Instant,
    frame_started: bool,
    flipped: bool,
    input_back: bool,
}

struct QueuedFrame {
    render_us: u64,
    input_since: Option<Instant>,
    /// The frame shows the locked scene (session_lock.rs: `locked` once it is on
    /// screen).
    locked: bool,
}

/// A connector as probed: its handle, the kernel's info and what mode.rs sees.
struct Probed {
    handle: connector::Handle,
    info: connector::Info,
    seen: ConnectorInfo,
}

/// Every connector of the device, probed (`force`: the kernel asks the display again).
fn probe(device: &DrmDevice, force: bool) -> Result<Vec<Probed>, String> {
    let resources = device
        .resource_handles()
        .map_err(|err| format!("DRM resources: {err}"))?;
    let mut out = Vec::new();
    for &handle in resources.connectors() {
        let Ok(info) = device.get_connector(handle, force) else {
            continue;
        };
        let seen = connector_info(handle, &info);
        out.push(Probed { handle, info, seen });
    }
    Ok(out)
}

/// The connector's name as outputs and logs use it ("HDMI-A-1").
fn connector_name(info: &connector::Info) -> String {
    format!("{}-{}", info.interface().as_str(), info.interface_id())
}

/// The CRTCs a connector can use, in the device's order.
fn possible_crtcs(device: &DrmDevice, info: &connector::Info) -> Vec<crtc::Handle> {
    let Ok(resources) = device.resource_handles() else {
        return Vec::new();
    };
    let mut crtcs = Vec::new();
    for crtc in info
        .encoders()
        .iter()
        .filter_map(|&encoder| device.get_encoder(encoder).ok())
        .flat_map(|encoder| resources.filter_crtcs(encoder.possible_crtcs()))
    {
        if !crtcs.contains(&crtc) {
            crtcs.push(crtc);
        }
    }
    crtcs
}

/// The kept choice of `name` as a mode it offers (non-interlaced), if it is one.
fn kept_mode_of(info: &connector::Info, kept: &str) -> Option<Mode> {
    let Some(crate::display_mode::Choice::Mode(name)) = crate::display_mode::Choice::parse(kept)
    else {
        return None;
    };
    info.modes()
        .iter()
        .find(|m| mode_name_of(m) == name && !m.flags().contains(ModeFlags::INTERLACE))
        .copied()
}

/// A head planned at startup: the connector, its CRTC, the modes to test in order.
struct Planned {
    probed: Probed,
    crtc: crtc::Handle,
    candidates: Vec<Mode>,
}

/// The heads to try at startup (see heads.rs): connected connectors by id, each with a
/// CRTC and its candidates (the mode kept in Settings first, if the display still
/// offers it; then the M9 rule's; with `--mode` in debug builds the primary tries only
/// the requested one). The first is the primary.
fn plan_heads(
    device: &DrmDevice,
    #[cfg_attr(not(debug_assertions), expect(unused_variables))] options: &Options,
    kept: &crate::settings::Settings,
) -> Result<Vec<Planned>, Box<dyn Error>> {
    let mut probed = probe(device, true)?;
    let seen: Vec<ConnectorInfo> = probed.iter().map(|p| p.seen.clone()).collect();
    let order = heads::connector_order(&seen);
    if order.is_empty() {
        return Err("no connected display".into());
    }
    let mut chosen: Vec<(Probed, Vec<Mode>)> = Vec::new();
    // Taken out of `probed` in order (indexes shift: remove the highest first).
    let mut taken: Vec<(usize, Probed)> = Vec::new();
    let mut by_index: Vec<usize> = order.clone();
    by_index.sort_unstable_by(|a, b| b.cmp(a));
    for i in by_index {
        taken.push((i, probed.remove(i)));
    }
    for (n, &i) in order.iter().enumerate() {
        let at = taken.iter().position(|(j, _)| *j == i).expect("taken");
        let (_, p) = taken.remove(at);
        let primary = n == 0;
        let name = connector_name(&p.info);
        let list = mode::candidates(&p.seen);
        #[cfg(debug_assertions)]
        #[allow(unused_mut)]
        let mut list = list;
        #[cfg(debug_assertions)]
        let requested = primary && options.mode.is_some();
        #[cfg(not(debug_assertions))]
        let requested = false;
        #[cfg(debug_assertions)]
        if let Some(request) = options.mode.filter(|_| primary) {
            let found = mode::requested(&p.seen, request);
            if found.is_empty() {
                let offered: Vec<String> = p.info.modes().iter().map(mode_name).collect();
                return Err(format!(
                    "--mode {}x{}@{} is not offered; offered: {}",
                    request.width,
                    request.height,
                    request.refresh,
                    offered.join(", ")
                )
                .into());
            }
            tracing::info!(?request, "--mode: only the requested mode is tried");
            list = found;
        }
        if list.is_empty() {
            if primary {
                return Err("the display offers no usable (non-interlaced) mode".into());
            }
            tracing::warn!(
                connector = name,
                "no usable (non-interlaced) mode; not driven"
            );
            continue;
        }
        let mut candidates: Vec<Mode> = list.iter().map(|&i| p.info.modes()[i]).collect();
        // The mode kept in Settings: per connector (M2.4); the plain value for the
        // primary until it is kept per connector.
        let kept_text = match kept.monitor_output(&name) {
            Some(saved) => Some(saved.mode.clone()),
            None if primary => Some(kept.monitor_mode.clone()),
            None => None,
        };
        if !requested && let Some(mode) = kept_text.and_then(|t| kept_mode_of(&p.info, &t)) {
            tracing::info!(
                connector = name,
                mode = mode_name(&mode),
                "the mode kept in Settings is tried first"
            );
            candidates.insert(0, mode);
        }
        chosen.push((p, candidates));
    }
    let wanted: Vec<(u32, Vec<u32>)> = chosen
        .iter()
        .map(|(p, _)| {
            let crtcs = possible_crtcs(device, &p.info);
            (
                u32::from(p.handle),
                crtcs.into_iter().map(u32::from).collect(),
            )
        })
        .collect();
    let crtcs = heads::assign_crtcs(&wanted, &[]);
    let mut planned = Vec::new();
    for ((p, candidates), crtc) in chosen.into_iter().zip(crtcs) {
        let crtc = match crtc.and_then(crtc_handle(device)) {
            Some(crtc) => crtc,
            None if planned.is_empty() && wanted.len() == 1 => {
                return Err("no CRTC for the connector".into());
            }
            None => {
                tracing::warn!(
                    connector = connector_name(&p.info),
                    "no CRTC left for it; not driven"
                );
                continue;
            }
        };
        planned.push(Planned {
            probed: p,
            crtc,
            candidates,
        });
    }
    if planned.is_empty() {
        return Err("no CRTC for any connected display".into());
    }
    Ok(planned)
}

/// A CRTC id back to its handle (one of the device's).
fn crtc_handle(device: &DrmDevice) -> impl Fn(u32) -> Option<crtc::Handle> + '_ {
    move |id| {
        device
            .resource_handles()
            .ok()?
            .crtcs()
            .iter()
            .copied()
            .find(|c| u32::from(*c) == id)
    }
}

/// One head of a combined test commit.
#[derive(Clone, Copy)]
struct TestHead {
    connector: connector::Handle,
    crtc: crtc::Handle,
    mode: Mode,
}

/// One atomic TEST_ONLY commit of the whole display state with only `heads` lit, each
/// at its mode on its CRTC with a test buffer on its primary plane, every other CRTC,
/// connector and plane off: what the screens would be after the next modeset. Nothing
/// is committed. Bandwidth or clock limits that refuse two heads that each pass alone
/// show here. Legacy (non-atomic) drivers cannot test: Ok.
fn combined_test(device: &DrmDevice, heads: &[TestHead]) -> Result<(), String> {
    use smithay::reexports::drm::{
        buffer::DrmFourcc,
        control::{AtomicCommitFlags, atomic::AtomicModeReq, property::Value},
    };
    if !device.is_atomic() {
        return Ok(());
    }
    let resources = device
        .resource_handles()
        .map_err(|e| format!("resources: {e}"))?;
    let planes = device.plane_handles().map_err(|e| format!("planes: {e}"))?;
    let mut req = AtomicModeReq::new();
    let mut blobs = Vec::new();
    let mut buffers = Vec::new();
    let result = (|| {
        let mut primaries = Vec::new();
        for head in heads {
            let primary = device
                .planes(&head.crtc)
                .map_err(|e| format!("planes of the CRTC: {e}"))?
                .primary
                .first()
                .map(|p| p.handle)
                .ok_or("no primary plane")?;
            primaries.push(primary);
            let (w, h) = head.mode.size();
            let db = device
                .create_dumb_buffer((u32::from(w), u32::from(h)), DrmFourcc::Xrgb8888, 32)
                .map_err(|e| format!("test buffer: {e}"))?;
            let fb = device.add_framebuffer(&db, 24, 32);
            buffers.push((db, fb.as_ref().ok().copied()));
            let fb = fb.map_err(|e| format!("test framebuffer: {e}"))?;
            let blob = device
                .create_property_blob(&head.mode)
                .map_err(|e| format!("mode blob: {e}"))?;
            if let Value::Blob(id) = blob {
                blobs.push(id);
            }
            req.add_property(
                head.connector,
                prop(device, head.connector, "CRTC_ID")?,
                Value::CRTC(Some(head.crtc)),
            );
            req.add_property(head.crtc, prop(device, head.crtc, "MODE_ID")?, blob);
            req.add_property(
                head.crtc,
                prop(device, head.crtc, "ACTIVE")?,
                Value::Boolean(true),
            );
            let set = |req: &mut AtomicModeReq, name: &str, value: Value| -> Result<(), String> {
                req.add_property(primary, prop(device, primary, name)?, value);
                Ok(())
            };
            set(&mut req, "FB_ID", Value::Framebuffer(Some(fb)))?;
            set(&mut req, "CRTC_ID", Value::CRTC(Some(head.crtc)))?;
            set(&mut req, "SRC_X", Value::UnsignedRange(0))?;
            set(&mut req, "SRC_Y", Value::UnsignedRange(0))?;
            set(&mut req, "SRC_W", Value::UnsignedRange(u64::from(w) << 16))?;
            set(&mut req, "SRC_H", Value::UnsignedRange(u64::from(h) << 16))?;
            set(&mut req, "CRTC_X", Value::SignedRange(0))?;
            set(&mut req, "CRTC_Y", Value::SignedRange(0))?;
            set(&mut req, "CRTC_W", Value::UnsignedRange(u64::from(w)))?;
            set(&mut req, "CRTC_H", Value::UnsignedRange(u64::from(h)))?;
        }
        for &connector in resources.connectors() {
            if !heads.iter().any(|h| h.connector == connector) {
                req.add_property(
                    connector,
                    prop(device, connector, "CRTC_ID")?,
                    Value::CRTC(None),
                );
            }
        }
        for &crtc in resources.crtcs() {
            if !heads.iter().any(|h| h.crtc == crtc) {
                req.add_property(crtc, prop(device, crtc, "MODE_ID")?, Value::Blob(0));
                req.add_property(crtc, prop(device, crtc, "ACTIVE")?, Value::Boolean(false));
            }
        }
        for &plane in &planes {
            if !primaries.contains(&plane) {
                req.add_property(
                    plane,
                    prop(device, plane, "FB_ID")?,
                    Value::Framebuffer(None),
                );
                req.add_property(plane, prop(device, plane, "CRTC_ID")?, Value::CRTC(None));
            }
        }
        device
            .atomic_commit(
                AtomicCommitFlags::TEST_ONLY | AtomicCommitFlags::ALLOW_MODESET,
                req,
            )
            .map_err(|e| format!("combined test commit refused: {e}"))
    })();
    for blob in blobs {
        let _ = device.destroy_property_blob(blob);
    }
    for (db, fb) in buffers {
        if let Some(fb) = fb {
            let _ = device.destroy_framebuffer(fb);
        }
        let _ = device.destroy_dumb_buffer(db);
    }
    result
}

/// The handle of the property `name` of a DRM object.
fn prop<H: smithay::reexports::drm::control::ResourceHandle>(
    device: &DrmDevice,
    handle: H,
    name: &str,
) -> Result<smithay::reexports::drm::control::property::Handle, String> {
    let props = device
        .get_properties(handle)
        .map_err(|e| format!("properties: {e}"))?;
    let (ids, _) = props.as_props_and_values();
    for &id in ids {
        if let Ok(info) = device.get_property(id)
            && info.name().to_str() == Ok(name)
        {
            return Ok(id);
        }
    }
    Err(format!("no {name} property"))
}

/// Every property of a DRM object with its raw value.
fn values<H: smithay::reexports::drm::control::ResourceHandle>(
    device: &DrmDevice,
    handle: H,
) -> Result<BTreeMap<String, u64>, String> {
    let props = device
        .get_properties(handle)
        .map_err(|e| format!("properties: {e}"))?;
    let (ids, raw) = props.as_props_and_values();
    ids.iter()
        .zip(raw)
        .map(|(&id, &value)| {
            let info = device
                .get_property(id)
                .map_err(|e| format!("a property: {e}"))?;
            Ok((info.name().to_string_lossy().into_owned(), value))
        })
        .collect()
}

/// The value of the property `name`, which every atomic driver has.
fn value(of: &BTreeMap<String, u64>, name: &str) -> Result<u64, String> {
    of.get(name)
        .copied()
        .ok_or_else(|| format!("no {name} property"))
}

/// The display as it is now, for takeover.rs. Only read.
fn look_at_display(
    device: &DrmDevice,
    (connector, crtc): (connector::Handle, crtc::Handle),
    mode: &Mode,
) -> Result<Found, String> {
    let mut found = Found::default();
    let resources = device
        .resource_handles()
        .map_err(|e| format!("resources: {e}"))?;
    let mut crtc_values = BTreeMap::new();
    for &c in resources.crtcs() {
        let of = values(device, c)?;
        if value(&of, "ACTIVE")? != 0 {
            found.lit.push(u32::from(c));
        }
        if c == crtc {
            crtc_values = of;
        }
    }
    let mut connector_values = BTreeMap::new();
    for &c in resources.connectors() {
        let of = values(device, c)?;
        let on = value(&of, "CRTC_ID")?;
        if on != 0 {
            found.routed.push((u32::from(c), on as u32));
        }
        if c == connector {
            connector_values = of;
        }
    }
    for plane in device.plane_handles().map_err(|e| format!("planes: {e}"))? {
        let of = values(device, plane)?;
        let on = value(&of, "CRTC_ID")?;
        let picture = value(&of, "FB_ID")? as u32;
        if on != 0 || picture != 0 {
            found.planes.push(Plane {
                id: u32::from(plane),
                crtc: on as u32,
                // The kernel's DRM_PLANE_TYPE_PRIMARY.
                primary: value(&of, "type")? == 1,
                picture,
            });
        }
    }
    let running = device
        .get_crtc(crtc)
        .map_err(|e| format!("the CRTC: {e}"))?
        .mode();
    found.same_mode = running
        .as_ref()
        .is_some_and(|m| same_timings(m, mode) && m.flags() == mode.flags());
    found.leftover = takeover::leftover(&crtc_values, &connector_values);
    tracing::info!(
        found = running.as_ref().map(mode_name),
        wanted = mode_name(mode),
        same = found.same_mode,
        "the display's mode at start"
    );
    Ok(found)
}

/// One TEST_ONLY commit of our mode on our CRTC without leave to do a modeset: whether
/// the driver, too, sees nothing to change. Nothing is committed.
fn flip_test(
    device: &DrmDevice,
    (connector, crtc): (connector::Handle, crtc::Handle),
    mode: &Mode,
) -> Result<(), String> {
    use smithay::reexports::drm::control::{
        AtomicCommitFlags, atomic::AtomicModeReq, property::Value,
    };
    let blob = device
        .create_property_blob(mode)
        .map_err(|e| format!("mode blob: {e}"))?;
    let result = (|| {
        let mut req = AtomicModeReq::new();
        let on = Value::CRTC(Some(crtc));
        req.add_property(connector, prop(device, connector, "CRTC_ID")?, on);
        req.add_property(crtc, prop(device, crtc, "MODE_ID")?, blob);
        let active = Value::Boolean(true);
        req.add_property(crtc, prop(device, crtc, "ACTIVE")?, active);
        device
            .atomic_commit(AtomicCommitFlags::TEST_ONLY, req)
            .map_err(|e| format!("test commit without a modeset refused: {e}"))
    })();
    if let Value::Blob(id) = blob {
        let _ = device.destroy_property_blob(id);
    }
    result
}

/// How the one head's first frame takes the display over (takeover.rs). Whatever cannot
/// be read or is refused means the reset.
fn take_over(
    device: &DrmDevice,
    head: &Planned,
    surface: &DrmSurface,
    mode: &Mode,
    before: Option<&(Found, Duration)>,
) -> Start {
    if !device.is_atomic() {
        return Start::Reset("the driver has no atomic modesetting");
    }
    let path = (head.probed.handle, head.crtc);
    let ours = Ours {
        connector: u32::from(path.0),
        crtc: u32::from(path.1),
        plane: u32::from(surface.plane()),
    };
    let interface = head.probed.info.interface();
    let found = match look_at_display(device, path, mode) {
        // The kernel sets link-status on DisplayPort only (a laptop's panel included).
        Ok(found) => Found {
            link_told: matches!(
                interface,
                connector::Interface::DisplayPort | connector::Interface::EmbeddedDisplayPort
            ),
            ..found
        },
        Err(err) => {
            tracing::warn!(err, "the display's state could not be read");
            return Start::Reset("the display's state could not be read");
        }
    };
    let found = Found {
        handed_over: before.is_some_and(|(before, at)| {
            takeover::handed_over(before, &found, now().saturating_sub(*at), ours)
        }),
        ..found
    };
    tracing::debug!(?before, ?found, ?ours, "the display as it was found");
    let start = takeover::choose(&found, ours);
    if start == Start::Flip
        && let Err(err) = flip_test(device, path, mode)
    {
        tracing::warn!(err, "the display's mode cannot be kept");
        return Start::Reset("the driver wants a modeset for the mode that runs");
    }
    start
}

/// The display while the login screen is in front, for `takeover::handed_over`. Reading
/// needs no DRM master.
fn look_before(device: &DrmDevice, head: &Planned) -> Option<(Found, Duration)> {
    look_at_display(device, (head.probed.handle, head.crtc), &head.candidates[0])
        .inspect_err(|err| tracing::warn!(err, "the display's state could not be read"))
        .ok()
        .map(|found| (found, now()))
}

/// Whether this process is DRM master. An ioctl only the master may use, with nothing to
/// find: it authenticates our own descriptor, which logind opened as root, so it already
/// is.
#[expect(deprecated, reason = "asked for its answer, not to render")]
fn is_master(device: &DrmDevice) -> bool {
    use smithay::reexports::drm::Device;
    let asked = device
        .generate_auth_token()
        .and_then(|token| device.authenticate_auth_token(token));
    !asked.is_err_and(|err| master_gone(&err))
}

/// A step of the start, for measuring it: the time since sash-wm's main, and how long the
/// step took if it is known.
fn log_step(state: &Sash, step: &'static str, took: Option<Duration>) {
    tracing::info!(
        at_ms = state.started.elapsed().as_millis() as u64,
        took_ms = took.map(|t| t.as_millis() as u64),
        step,
        "start-up"
    );
}

/// A context whose work the graphics card takes before the apps' ("Keep the desktop
/// smooth", owner, 2026-12-23), where the driver has priorities and grants it; else one as
/// before. Not part of the switch: it takes nothing from anyone while nothing competes.
/// (A driver may lower it without an error; Smithay logs what it is.)
fn context(display: &EGLDisplay) -> Result<EGLContext, smithay::backend::egl::Error> {
    EGLContext::new_with_priority(display, ContextPriority::High).or_else(|err| {
        tracing::info!(%err, "no graphics context with a high priority; one without");
        EGLContext::new(display)
    })
}

/// What everything is drawn with, on the device's descriptor.
fn rendering(
    fd: &DrmDeviceFd,
) -> Result<(GbmDevice<DrmDeviceFd>, EGLDisplay, GlesRenderer), String> {
    let gbm = GbmDevice::new(fd.clone()).map_err(|err| format!("GBM device: {err}"))?;
    // Safety: the display and context live as long as the renderer that owns them.
    let display = unsafe { EGLDisplay::new(gbm.clone()) }.map_err(|err| format!("EGL: {err}"))?;
    let context = context(&display).map_err(|err| format!("EGL context: {err}"))?;
    let renderer =
        unsafe { GlesRenderer::new(context) }.map_err(|err| format!("GLES renderer: {err}"))?;
    Ok((gbm, display, renderer))
}

/// Our session was just brought to the front; DRM master may come a moment later
/// (waiting.rs has the rule).
fn wait_for_master(device: &DrmDevice) -> Result<(), String> {
    let mut turn = Turn::default();
    turn.activated(now());
    loop {
        match turn.next(now(), || is_master(device)) {
            waiting::Next::Take => return Ok(()),
            waiting::Next::Wait | waiting::Next::AskAgain => std::thread::sleep(waiting::ASK),
            waiting::Next::GiveUp => {
                return Err("the display was not given to this session".into());
            }
        }
    }
}

/// Starts the DRM backend. Any error before the event loop runs drops what was opened
/// (the device and session are released) and is returned with a message.
pub fn start(
    event_loop: &EventLoop<'static, Server>,
    state: &mut Sash,
    redraw_requests: PingSource,
    options: Options,
) -> Result<(), Box<dyn Error>> {
    let guard = state.handover.as_ref().and_then(|_| {
        let guard = Guard::start();
        if guard.is_none() {
            tracing::warn!("nothing ends a start that hangs: the terminal is not known");
        }
        guard
    });
    let (mut session, session_events) = LibSeatSession::new()
        .map_err(|err| format!("could not open a seat session (libseat): {err}"))?;
    // The login screen is still in front (handover.rs): what needs no display is done
    // meanwhile (waiting.rs).
    let mut waits = state.handover.is_some() && !session.is_active();
    let mut session_events = Some(if waits {
        tracing::info!("starting while the login screen is in front");
        session_events
    } else {
        wait_until_active(&session, session_events, Some(SESSION_WAIT))?
    });
    let seat = session.seat();
    let path = choose_gpu(&seat)?;
    tracing::info!(seat, gpu = %path.display(), "DRM backend");

    let fd = session
        .open(
            &path,
            OFlags::RDWR | OFlags::CLOEXEC | OFlags::NOCTTY | OFlags::NONBLOCK,
        )
        .map_err(|err| format!("could not open {}: {err}", path.display()))?;
    let fd = DrmDeviceFd::new(DeviceFd::from(fd));
    // Outputs are not disabled on open: nothing is committed until a mode has passed
    // its test commit.
    let (mut device, device_events) =
        DrmDevice::new(fd.clone(), false).map_err(|err| format!("DRM device: {err}"))?;
    if waits {
        // Not ours yet: nothing of Smithay's may commit, also when it is dropped.
        device.pause();
    }
    // Refused behind the login screen: perhaps only because we are not in front (a driver
    // that wants more than the descriptor logind gave us). The start of before the
    // handover, then, however long that takes.
    let in_front = || {
        let events = session_events.take().ok_or("no session events")?;
        let events = wait_until_active(&session, events, None).map_err(|err| err.to_string())?;
        session_events = Some(events);
        wait_for_master(&device)?;
        device
            .activate(false)
            .map_err(|err| format!("the DRM device could not be taken: {err}"))
    };
    let (gbm, display, mut renderer) =
        taking::prepare(&mut waits, || rendering(&fd), in_front).inspect_err(|_| device.pause())?;
    let session_events = session_events.ok_or("no session events")?;

    log_step(state, "GPU ready", None);

    // The kept modes (Settings, step S3 and M2.4).
    let kept = options
        .kept_modes
        .then(crate::settings::state_path)
        .flatten()
        .map(|p| crate::settings::load(&p))
        .unwrap_or_default();
    let planned = plan_heads(&device, &options, &kept)?;
    for p in &planned {
        tracing::info!(
            connector = connector_name(&p.probed.info),
            size_mm = ?p.probed.info.size().unwrap_or((0, 0)),
            candidates = ?p.candidates.iter().map(mode_name).collect::<Vec<_>>(),
            "mode candidates"
        );
    }
    #[cfg(debug_assertions)]
    let faults = mode_faults_from_env()?;
    let (mut lit, mut combined_tests, mut first) = (Vec::new(), true, FirstFlip::default());
    if !waits {
        #[cfg(debug_assertions)]
        let fault = |name: &str, mode: &Mode| injected_fault(&faults, name, mode);
        #[cfg(not(debug_assertions))]
        let fault = |_: &str, _: &Mode| Ok(());
        (lit, combined_tests) = choose_heads(&mut device, &planned, &fault)?;
        let how = take_display(&mut device, &planned, &lit, None)?;
        first = FirstFlip::new(how, false);
    }
    log_step(state, "display checked", None);
    // sash-wm draws the arrow here (cursor plane or composited).
    state.draws_named_cursor = true;
    // The theme's default shape is loaded at startup; every other one on first use.
    match state
        .cursor_theme
        .image(smithay::input::pointer::CursorIcon::Default)
    {
        Some(image) => tracing::info!(frames = image.frames.len(), "cursor theme loaded"),
        None => tracing::warn!("no cursor theme: the built-in arrow is drawn"),
    }
    let renderer_formats = renderer.egl_context().dmabuf_render_formats().clone();
    let mut heads = Vec::new();
    for (i, surface, mode) in lit {
        let output = make_output(state, &planned[i], mode);
        let formats = renderer_formats.clone();
        let head = make_head(&planned[i], surface, mode, output, &gbm, formats, &device)?;
        heads.push(head);
    }
    let waiting = waits.then(|| {
        // Every display gets its output with the mode tried first, so the shell can draw.
        let outputs = planned
            .iter()
            .map(|p| make_output(state, p, p.candidates[0]))
            .collect();
        let before = planned.first().and_then(|p| look_before(&device, p));
        Waiting {
            outputs,
            before,
            turn: Turn::default(),
            asking: false,
            recheck: false,
            reset: false,
        }
    });

    let dmabuf_offer = dmabuf::offer(&mut renderer);
    state.enable_presentation();

    let drm = Rc::new_cyclic(|this| {
        RefCell::new(Drm {
            session: session.clone(),
            seat: seat.clone(),
            device,
            gbm,
            heads,
            renderer,
            libinput: None,
            startup: Startup::new(now(), first.taken_over()),
            first,
            guard,
            hold_over: false,
            options,
            waiting,
            planned,
            tracker: SessionTracker::default(),
            devices: input::Devices::default(),
            arrow: render::arrow_buffer(),
            recheck: recheck::Recheck::default(),
            flips_refused: 0,
            resume: None,
            recovery: Recovery::default(),
            retry_armed: false,
            egl_display: display.clone(),
            combined_tests,
            #[cfg(debug_assertions)]
            render_faults: Faults::from_env(|name| std::env::var(name).ok()),
            this: this.clone(),
            #[cfg(debug_assertions)]
            faults,
        })
    });
    // Each monitor's modes (display_mode.rs): offered to Settings; a chosen one is
    // applied here.
    drm.borrow_mut().settings_learn_all(state);
    let drm_for_modes = Rc::downgrade(&drm);
    state.monitor.set_mode = Some(Box::new(move |state, name, change| {
        let drm = drm_for_modes.upgrade()?;
        let mut drm = free(&drm, "a mode")?;
        drm.change_mode(name, change, state)
    }));
    // Night light (night_light.rs): the warmth goes on every CRTC's ramp.
    let drm_for_gamma = Rc::downgrade(&drm);
    state.night_light.set = Some(Box::new(move |wanted| {
        let Some(drm) = drm_for_gamma.upgrade() else {
            return false;
        };
        let Some(mut drm) = free(&drm, "the night light") else {
            return true;
        };
        let mut any = false;
        for h in 0..drm.heads.len() {
            drm.heads[h].gamma.wanted = wanted;
            any |= drm.apply_gamma(h);
        }
        any
    }));
    // Software brightness (brightness.rs): one display's ramp. Busy (a head being added
    // holds the device): None, and the new head takes its value itself.
    let drm_for_dim = Rc::downgrade(&drm);
    state.brightness.set = Some(Box::new(move |name, percent| {
        let drm = drm_for_dim.upgrade()?;
        let mut drm = drm.try_borrow_mut().ok()?;
        if drm.waiting.is_some() {
            return None;
        }
        let Some(h) = drm.heads.iter().position(|head| head.name == name) else {
            return Some(false);
        };
        drm.heads[h].gamma.dim = Some(percent).filter(|&p| p < 100);
        Some(drm.apply_gamma(h))
    }));
    // The screen's power (idle.rs): off for idleness, on at the next input.
    let drm_for_screen = Rc::downgrade(&drm);
    state.idle.set_screen = Some(Box::new(move |state, off| {
        drm_for_screen.upgrade().is_some_and(|drm| {
            free(&drm, "the screen's power").is_some_and(|mut drm| drm.set_screen_off(off, state))
        })
    }));
    // The pointer settings (settings.rs) reach every libinput device.
    let drm_for_settings = Rc::downgrade(&drm);
    state.input_settings = Some(Box::new(move |settings| {
        if let Some(drm) = drm_for_settings.upgrade()
            && let Some(mut drm) = free(&drm, "the input settings")
        {
            drm.devices.set(*settings);
        }
    }));

    // The login screen's end (greeter.rs).
    let drm_for_leaving = Rc::downgrade(&drm);
    state.leave_display = Some(Box::new(move || {
        drm_for_leaving
            .upgrade()
            .is_some_and(|drm| drm.borrow_mut().leave_display())
    }));

    // Explicit sync on the device the clients' buffers are imported on (syncobj.rs).
    state.enable_syncobj(fd.clone());

    if let Some((main_device, formats)) = dmabuf_offer {
        let for_imports = drm.clone();
        state.enable_dmabuf(
            main_device,
            formats,
            Box::new(move |buffer| {
                free(&for_imports, "a buffer")
                    .is_some_and(|mut drm| drm.renderer.import_dmabuf(buffer, None).is_ok())
            }),
        );
    }

    let mut vt_session = session.clone();
    state.vt_switch = Some(Box::new(move |vt| {
        if let Err(err) = vt_session.change_vt(vt) {
            tracing::warn!(vt, %err, "VT switch failed");
        }
    }));

    insert_sources(
        &event_loop.handle(),
        &drm,
        redraw_requests,
        session_events,
        device_events,
    )?;
    match UdevBackend::new(&seat) {
        Ok(udev) => {
            let for_udev = drm.clone();
            event_loop
                .handle()
                .insert_source(udev, move |event, _, server| {
                    tracing::info!(?event, "udev event");
                    let mut drm = for_udev.borrow_mut();
                    if let UdevEvent::Changed { device_id } = event
                        && device_id == drm.device.device_id()
                    {
                        drm.device_changed(&mut server.state);
                    }
                })
                .map_err(|err| err.error)?;
        }
        Err(err) => tracing::warn!(%err, "no udev monitor; a disconnect is not noticed"),
    }

    if waits {
        start_waiting(&drm, state)?;
    } else {
        // The login screen is gone already: nothing rises (arrival.rs).
        state.end_arrival();
        // The first frames; the ramps follow their page flips. A frame that waits for the
        // shell is drawn when it is there; the timer ends the wait, and the input devices'.
        {
            let mut drm = drm.borrow_mut();
            drm.startup = Startup::new(now(), first.taken_over());
            for h in 0..drm.heads.len() {
                drm.render(h, state);
            }
        }
        if state.greeter.is_some() || state.handover.is_some() {
            // The login screen loads meanwhile, and is served only after this. After one
            // the terminal's own keyboard is off: no key works before this either.
            drm.borrow_mut().startup.input_first();
            open_input(&drm, state);
            drm.borrow_mut().startup.wait_from(now());
        }
        arm_hold(&drm, state)?;
        if let Some(handover) = &mut state.handover {
            // Our session is in front already: nothing was waited for.
            handover.ready();
        }
    }
    state.update_night_light();
    log_step(state, "backend ready", None);
    Ok(())
}

/// The backend, for a call from the compositor's state. None (and an error in the log) if
/// the backend is what called the state: a bug, but not one to end the session for.
fn free<'a>(drm: &'a RefCell<Drm>, what: &'static str) -> Option<RefMut<'a, Drm>> {
    let free = drm.try_borrow_mut();
    if free.is_err() {
        tracing::error!(what, "asked of the backend while it was busy; left out");
    }
    free.ok()
}

/// Ends the first frame's wait for the shell, and the input devices' for the desktop
/// (startup.rs).
fn arm_hold(drm: &Rc<RefCell<Drm>>, state: &mut Sash) -> Result<(), Box<dyn Error>> {
    let for_start = Rc::downgrade(drm);
    state
        .loop_handle
        .insert_source(Timer::from_duration(startup::HOLD), move |_, _, server| {
            if let Some(drm) = for_start.upgrade() {
                let mut drm = drm.borrow_mut();
                if drm.startup.is_holding() {
                    for h in 0..drm.heads.len() {
                        drm.render(h, &mut server.state);
                    }
                }
                drm.want_input(&mut server.state);
                drm.hold_over = true;
                drm.keyboard_works();
            }
            TimeoutAction::Drop
        })
        .map_err(|err| err.error)?;
    Ok(())
}

/// The heads that can be lit: for each, its place in `planned`, its surface and the mode
/// that passed.
type Lit = Vec<(usize, DrmSurface, Mode)>;

/// The mode of every planned head, by test commits (heads.rs), and whether the driver
/// takes combined ones. `fault` is the fault injection of debug builds. Nothing is
/// committed; if no mode of any head passes, the display stays as it was.
fn choose_heads(
    device: &mut DrmDevice,
    planned: &[Planned],
    fault: &dyn Fn(&str, &Mode) -> Result<(), String>,
) -> Result<(Lit, bool), String> {
    let mut surfaces = Vec::new();
    for p in planned {
        match device.create_surface(p.crtc, p.candidates[0], &[p.probed.handle]) {
            Ok(surface) => surfaces.push(surface),
            Err(err) => {
                // Nothing was committed, and nothing is when the others are dropped.
                device.pause();
                let name = connector_name(&p.probed.info);
                return Err(format!("DRM surface on {name}: {err}"));
            }
        }
    }
    let several = planned.len() > 1;
    let mut combined_tests = true;
    let candidates: Vec<Vec<Mode>> = planned.iter().map(|p| p.candidates.clone()).collect();
    let names: Vec<String> = planned
        .iter()
        .map(|p| connector_name(&p.probed.info))
        .collect();
    let chosen = heads::choose_together(&candidates, mode_name, |i, chosen| {
        let mode = chosen[i].expect("the candidate under test");
        fault(&names[i], &mode)?;
        surfaces[i].use_mode(mode).map_err(|err| err.to_string())?;
        if !several {
            return Ok::<(), String>(());
        }
        let lit: Vec<TestHead> = chosen
            .iter()
            .enumerate()
            .filter_map(|(j, m)| {
                m.map(|mode| TestHead {
                    connector: planned[j].probed.handle,
                    crtc: planned[j].crtc,
                    mode,
                })
            })
            .collect();
        if lit.len() == 1 && combined_tests {
            // Whether the driver takes the combined commit at all: with one head that
            // passed on its own it must pass.
            if let Err(err) = combined_test(device, &lit) {
                tracing::warn!(
                    reason = err,
                    "combined test commits do not work on this driver; each display is tested on its own"
                );
                combined_tests = false;
            }
            return Ok(());
        }
        if combined_tests {
            combined_test(device, &lit)?;
        }
        Ok(())
    });
    if chosen.iter().all(Option::is_none) {
        // Nothing was committed. Pausing the device first makes dropping the surfaces
        // and the device commit nothing either: the display stays as it was.
        device.pause();
        drop(surfaces);
        let name = &names[0];
        return Err(if several {
            format!(
                "no mode of any display passed its test commit ({} displays, see the log); \
                 the displays were left untouched",
                planned.len()
            )
        } else {
            format!(
                "no mode of {name} passed its test commit ({} tried, see the log); the \
                 display was left untouched",
                planned[0].candidates.len()
            )
        });
    }
    // The heads left dark go before the reset (whatever their surfaces commit when
    // dropped, the reset turns off anyway).
    let mut lit = Lit::new();
    for (i, (surface, mode)) in surfaces.into_iter().zip(chosen).enumerate() {
        match mode {
            Some(mode) => lit.push((i, surface, mode)),
            None => tracing::warn!(
                connector = names[i],
                "no mode passed beside the other displays; this one stays dark"
            ),
        }
    }
    Ok((lit, combined_tests))
}

/// Takes the display over, once a mode passed. Unless the first frame can go straight
/// onto what the display shows (one display only), every output is turned off now, and
/// only ours come back. `before`: the display as it was while the login screen was in
/// front.
fn take_display(
    device: &mut DrmDevice,
    planned: &[Planned],
    lit: &Lit,
    before: Option<&(Found, Duration)>,
) -> Result<Start, String> {
    let how = match lit.as_slice() {
        [(i, surface, mode)] if planned.len() == 1 => {
            take_over(device, &planned[*i], surface, mode, before)
        }
        _ => Start::Reset("several displays"),
    };
    if let Start::Reset(why) = how {
        return reset_display(device, why);
    }
    tracing::info!(?how, why = how.why(), "taking the display over");
    Ok(how)
}

/// Every output is turned off, and only ours come back.
fn reset_display(device: &mut DrmDevice, why: &'static str) -> Result<Start, String> {
    tracing::info!(why, "taking the display over: everything off first");
    device
        .reset_state()
        .map_err(|err| format!("DRM state reset: {err}"))?;
    Ok(Start::Reset(why))
}

/// The output clients see for a planned head, at `mode`.
fn make_output(state: &mut Sash, p: &Planned, mode: Mode) -> Output {
    let name = connector_name(&p.probed.info);
    let size_mm = p.probed.info.size().unwrap_or((0, 0));
    state.monitor.set_saved(&name);
    let output = output::create_physical(
        state,
        &name,
        (size_mm.0 as i32, size_mm.1 as i32),
        mode.into(),
        u32::from(p.probed.handle),
    );
    // Its scale (debug builds: SASH_DEBUG_SCALE) and the layout on its logical
    // size; the kept scale is applied with the settings, before any client connects.
    if let Some(m) = state.windows.monitor_of_output(&output) {
        state.set_monitor_scale(m, output::chosen_scale(1.0));
    }
    output
}

/// A planned head at the mode that passed, drawing on `surface`.
fn make_head(
    p: &Planned,
    surface: DrmSurface,
    mode: Mode,
    output: Output,
    gbm: &GbmDevice<DrmDeviceFd>,
    formats: smithay::backend::allocator::format::FormatSet,
    device: &DrmDevice,
) -> Result<Head, String> {
    let name = connector_name(&p.probed.info);
    if let Err(err) = surface.use_vrr(false) {
        tracing::debug!(%err, "VRR could not be turned off (no VRR property?)");
    }
    tracing::info!(
        connector = name,
        mode = mode_name(&mode),
        timings = ?mode,
        "output"
    );
    let compositor = new_compositor(&output, surface, gbm, formats, device)
        .map_err(|err| format!("DRM compositor on {name}: {err}"))?;
    let size_mm = p.probed.info.size().unwrap_or((0, 0));
    Ok(Head::new(
        p.probed.handle,
        name,
        mode,
        compositor,
        output,
        size_mm,
    ))
}

/// A head's compositor on its surface.
fn new_compositor(
    output: &Output,
    surface: DrmSurface,
    gbm: &GbmDevice<DrmDeviceFd>,
    renderer_formats: smithay::backend::allocator::format::FormatSet,
    device: &DrmDevice,
) -> Result<Compositor, String> {
    let allocator = GbmAllocator::new(
        gbm.clone(),
        GbmBufferFlags::RENDERING | GbmBufferFlags::SCANOUT,
    );
    // No direct scan-out of client buffers yet: everything is composited.
    let exporter = GbmFramebufferExporter::new(gbm.clone(), None);
    DrmCompositor::new(
        output,
        surface,
        None,
        allocator,
        exporter,
        [Fourcc::Xrgb8888, Fourcc::Argb8888],
        renderer_formats,
        device.cursor_size(),
        Some(gbm.clone()),
    )
    .map_err(|err| err.to_string())
}

impl Head {
    fn new(
        connector: connector::Handle,
        name: String,
        mode: Mode,
        compositor: Compositor,
        output: Output,
        size_mm: (u32, u32),
    ) -> Self {
        let refresh = refresh_period(&mode);
        Self {
            connector,
            name,
            mode,
            compositor,
            output,
            pacer: Pacer::new(refresh),
            refresh,
            queued: None,
            idle_callbacks: Rc::new(Cell::new(false)),
            cap_timer: false,
            modeset_pending: false,
            blank_after_flip: false,
            offered: Vec::new(),
            revert_pending: None,
            watchdog: Watchdog::default(),
            watchdog_armed: false,
            gamma: Gamma::default(),
            size_mm,
        }
    }
}

/// Recovery failed: sash-wm exits cleanly (the session gives the display and the
/// console back, as on every exit) with `reason` as its error.
fn give_up(state: &mut Sash, reason: &str) {
    tracing::error!(reason, "the renderer could not be recovered; exiting");
    record!(state, "renderer_gave_up");
    state.fatal = Some(format!("the renderer could not be recovered: {reason}"));
    state.loop_signal.stop();
}

/// A commit refused because this process is no longer DRM master (EACCES): the
/// session is pausing.
fn master_gone(err: &std::io::Error) -> bool {
    err.raw_os_error() == Some(nix::errno::Errno::EACCES as i32)
}

/// One refresh period at `mode`, from its exact timings (the kernel's vrefresh is
/// rounded).
fn refresh_period(mode: &Mode) -> Duration {
    let (_, _, htotal) = mode.hsync();
    let (_, _, vtotal) = mode.vsync();
    let pixels = htotal as u64 * vtotal as u64;
    let clock_hz = mode.clock() as u64 * 1000;
    if pixels == 0 || clock_hz == 0 {
        // No usable timings: the rounded rate, at least 1 Hz.
        return Duration::from_secs(1) / mode.vrefresh().max(1);
    }
    Duration::from_nanos(pixels * 1_000_000_000 / clock_hz)
}

/// The monotonic clock, as the pacer and presentation-time use it.
fn now() -> Duration {
    Duration::from(Clock::<Monotonic>::new().now())
}

/// Two modes with the same timings (names and type flags aside).
fn same_timings(a: &Mode, b: &Mode) -> bool {
    a.size() == b.size()
        && a.clock() == b.clock()
        && a.hsync() == b.hsync()
        && a.vsync() == b.vsync()
}

/// How long sash-wm waits for its session to become the active one.
const SESSION_WAIT: Duration = Duration::from_secs(10);

/// Whether one of the signals that end sash-wm came. They are blocked and only read by
/// the event loop (main.rs), which does not run yet.
fn told_to_end() -> bool {
    use nix::libc;
    // SAFETY: `sigpending` fills the set in; an all-zero one is valid to start with.
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigpending(&mut set) == 0
            && [libc::SIGTERM, libc::SIGINT, libc::SIGHUP]
                .iter()
                .any(|signal| libc::sigismember(&set, *signal) == 1)
    }
}

/// Waits until the session is the active one on its seat (its VT is in front). Started
/// on a VT that is not in front yet, sash-wm must not touch the GPU before: it would not
/// be DRM master. Returns the notifier for the main event loop. `limit`: None waits for as
/// long as it takes, or until sash-wm is told to end.
fn wait_until_active(
    session: &LibSeatSession,
    notifier: LibSeatSessionNotifier,
    limit: Option<Duration>,
) -> Result<LibSeatSessionNotifier, Box<dyn Error>> {
    if session.is_active() {
        return Ok(notifier);
    }
    tracing::info!("waiting for the session to become active (its VT in front)");
    let mut event_loop: EventLoop<bool> = EventLoop::try_new()?;
    let dispatcher = Dispatcher::new(notifier, |event, _, active: &mut bool| {
        *active = matches!(event, SessionEvent::ActivateSession);
    });
    let token = event_loop
        .handle()
        .register_dispatcher(dispatcher.clone())
        .map_err(|err| format!("session events: {err}"))?;
    let start = Instant::now();
    let mut active = false;
    while !active && limit.is_none_or(|limit| start.elapsed() < limit) {
        if told_to_end() {
            return Err("told to end before the session became active".into());
        }
        event_loop.dispatch(Some(Duration::from_millis(100)), &mut active)?;
    }
    event_loop.handle().remove(token);
    drop(event_loop);
    if !active {
        return Err(format!(
            "the session did not become active within {} s",
            limit.unwrap_or_default().as_secs()
        )
        .into());
    }
    Ok(dispatcher.into_source_inner())
}

/// The GPU to use: udev's primary GPU on the seat when a display is connected to it,
/// else the first GPU with a connected display, else the primary (or the first) GPU.
/// Only one GPU is driven; others are listed and left alone. The primary GPU is the
/// one the firmware booted on (`boot_vga`), which on a machine with an iGPU and a
/// graphics card is often the iGPU with nothing plugged in (owner, 2026-12-22: Sash
/// stopped with "no connected display" once the kernel numbered the cards the other
/// way round).
fn choose_gpu(seat: &str) -> Result<PathBuf, Box<dyn Error>> {
    let all = all_gpus(seat).unwrap_or_default();
    if all.len() > 1 {
        tracing::warn!(?all, "several GPUs; only one is used");
    }
    let primary = primary_gpu(seat).ok().flatten();
    pick_gpu(primary, &all, |gpu| {
        has_connected_display(Path::new("/sys/class/drm"), gpu)
    })
    .ok_or_else(|| format!("no GPU found on seat {seat}").into())
}

/// choose_gpu's rule, apart from udev and sysfs.
fn pick_gpu(
    primary: Option<PathBuf>,
    all: &[PathBuf],
    connected: impl Fn(&Path) -> bool,
) -> Option<PathBuf> {
    if let Some(primary) = primary.as_ref().filter(|p| connected(p)) {
        return Some(primary.clone());
    }
    if let Some(other) = all.iter().find(|gpu| connected(gpu)) {
        tracing::info!(gpu = ?other, "the primary GPU has no display connected; using this one");
        return Some(other.clone());
    }
    primary.or_else(|| all.first().cloned())
}

/// Whether a connector of this GPU (a /dev/dri/cardN path) reports a connected display
/// in sysfs (`<drm>/cardN-*/status`). Unreadable means not connected.
fn has_connected_display(drm: &Path, gpu: &Path) -> bool {
    let Some(card) = gpu.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let prefix = format!("{card}-");
    let Ok(entries) = std::fs::read_dir(drm) else {
        return false;
    };
    entries.flatten().any(|entry| {
        entry
            .file_name()
            .to_str()
            .is_some_and(|n| n.starts_with(&prefix))
            && std::fs::read_to_string(entry.path().join("status"))
                .is_ok_and(|s| s.trim() == "connected")
    })
}

/// "WxH@R" with the exact refresh rate, for logs.
fn mode_name(mode: &Mode) -> String {
    let (width, height) = mode.size();
    let hz = exact_refresh_mhz(mode) as f64 / 1000.0;
    format!("{width}x{height}@{hz:.3}")
}

/// A mode as Settings sees it.
fn mode_name_of(mode: &Mode) -> ModeName {
    let (width, height) = mode.size();
    ModeName {
        width,
        height,
        mhz: exact_refresh_mhz(mode),
    }
}

/// The modes Settings may choose, with their timings (mode::offered).
fn offered_modes(info: &connector::Info) -> Vec<(ModeName, Mode)> {
    let connector = connector_info(info.handle(), info);
    mode::offered(&connector)
        .into_iter()
        .map(|(name, i)| (name, info.modes()[i]))
        .collect()
}

/// Tells Settings about the display on `info` at `mode` (display_mode.rs); the modes
/// offered, with their timings.
fn learn_display(state: &mut Sash, info: &connector::Info, mode: &Mode) -> Vec<(ModeName, Mode)> {
    let offered = offered_modes(info);
    let names = offered.iter().map(|(n, _)| *n).collect();
    let recommended = choose_output_recommended(info);
    let name = connector_name(info);
    state.set_monitor_for(&name, names, Some(mode_name_of(mode)), recommended);
    state.set_panel_for(
        &name,
        info.interface().as_str(),
        info.size().unwrap_or((0, 0)),
    );
    offered
}

/// The M9 rule's first choice (not yet validated), shown as recommended.
fn choose_output_recommended(info: &connector::Info) -> Option<ModeName> {
    let connector = connector_info(info.handle(), info);
    mode::candidates(&connector)
        .first()
        .map(|&i| mode_name_of(&info.modes()[i]))
}

/// The exact refresh rate in mHz: pixel clock / (htotal x vtotal); the kernel's
/// rounded rate if the timings are empty.
fn exact_refresh_mhz(mode: &Mode) -> u32 {
    let pixels = mode.hsync().2 as u64 * mode.vsync().2 as u64;
    if pixels == 0 {
        return mode.vrefresh() * 1000;
    }
    (mode.clock() as u64 * 1_000_000 / pixels) as u32
}

/// Tries the candidates in order with `test` (an atomic TEST_ONLY commit) and returns
/// the first that passes. Logs every candidate and why it was rejected.
fn validate<M: Copy, E: std::fmt::Display>(
    candidates: &[M],
    name: impl Fn(&M) -> String,
    mut test: impl FnMut(M) -> Result<(), E>,
) -> Option<M> {
    for (n, &mode) in candidates.iter().enumerate() {
        match test(mode) {
            Ok(()) => {
                tracing::info!(
                    n,
                    mode = name(&mode),
                    "mode candidate passed its test commit"
                );
                return Some(mode);
            }
            Err(err) => tracing::warn!(
                n,
                mode = name(&mode),
                reason = %err,
                "mode candidate rejected"
            ),
        }
    }
    None
}

/// A libinput device's capabilities, for the debug recorder.
#[cfg(feature = "debug-record")]
fn device_capabilities(device: &smithay::reexports::input::Device) -> Vec<crate::record::Json> {
    use smithay::reexports::input::DeviceCapability as Cap;
    [
        (Cap::Keyboard, "keyboard"),
        (Cap::Pointer, "pointer"),
        (Cap::Touch, "touch"),
        (Cap::TabletTool, "tablet_tool"),
        (Cap::TabletPad, "tablet_pad"),
        (Cap::Gesture, "gesture"),
        (Cap::Switch, "switch"),
    ]
    .into_iter()
    .filter(|(cap, _)| device.has_capability(*cap))
    .map(|(_, name)| name.into())
    .collect()
}

/// A connector as mode.rs sees it.
fn connector_info(handle: connector::Handle, info: &connector::Info) -> ConnectorInfo {
    ConnectorInfo {
        id: u32::from(handle),
        connected: info.state() == connector::State::Connected,
        size_mm: info.size().unwrap_or((0, 0)),
        modes: info.modes().iter().map(mode_info).collect(),
    }
}

/// A mode as mode.rs sees it.
fn mode_info(m: &Mode) -> ModeInfo {
    ModeInfo {
        width: m.size().0,
        height: m.size().1,
        refresh_mhz: exact_refresh_mhz(m),
        preferred: m.mode_type().contains(ModeTypeFlags::PREFERRED),
        interlaced: m.flags().contains(ModeFlags::INTERLACE),
    }
}

/// Debug builds: the fault injection asked for in the environment.
#[cfg(debug_assertions)]
fn mode_faults_from_env() -> Result<mode::ModeFaults, String> {
    let var = |name| std::env::var(name).ok();
    let faults = mode::ModeFaults::parse(
        var("SASH_DEBUG_REJECT_MODES").as_deref(),
        var("SASH_DEBUG_REJECT_ALL_MODES").as_deref(),
    )?;
    if !faults.is_empty() {
        tracing::warn!(?faults, "fault injection: these test commits will fail");
    }
    Ok(faults)
}

/// Debug builds: fails the test commit of `mode` if the fault injection says so.
#[cfg(debug_assertions)]
fn injected_fault(faults: &mode::ModeFaults, connector: &str, mode: &Mode) -> Result<(), String> {
    if faults.rejects(connector, &mode_info(mode)) {
        return Err(
            "fault injection (SASH_DEBUG_REJECT_MODES / SASH_DEBUG_REJECT_ALL_MODES)".into(),
        );
    }
    Ok(())
}

fn insert_sources(
    handle: &LoopHandle<'static, Server>,
    drm: &Rc<RefCell<Drm>>,
    redraw_requests: PingSource,
    session_events: LibSeatSessionNotifier,
    device_events: smithay::backend::drm::DrmDeviceNotifier,
) -> Result<(), Box<dyn Error>> {
    let for_redraws = drm.clone();
    handle
        .insert_source(redraw_requests, move |_, _, server| {
            for_redraws.borrow_mut().redraws_wanted(&mut server.state);
        })
        .map_err(|err| err.error)?;

    let for_flips = drm.clone();
    handle
        .insert_source(device_events, move |event, metadata, server| match event {
            DrmEvent::VBlank(crtc) => {
                for_flips
                    .borrow_mut()
                    .flip_complete(crtc, &mut server.state, metadata.take());
            }
            DrmEvent::Error(err) => tracing::error!(%err, "DRM device error"),
        })
        .map_err(|err| err.error)?;

    let for_session = drm.clone();
    handle
        .insert_source(session_events, move |event, _, server| {
            if for_session.borrow().waiting.is_some() {
                session_while_waiting(&for_session, event, &mut server.state);
                return;
            }
            let mut drm = for_session.borrow_mut();
            if server.state.login_is_over() {
                drm.tracker.login_over();
            }
            let steps = match event {
                SessionEvent::PauseSession => {
                    if server.state.login_is_over() {
                        // Nobody sees it any more.
                        server.state.end_farewell();
                    }
                    drm.resume = None;
                    drm.tracker.pause()
                }
                SessionEvent::ActivateSession => {
                    drm.resume = Some(ResumeTrace {
                        at: Instant::now(),
                        frame_started: false,
                        flipped: false,
                        input_back: false,
                    });
                    drm.timing_point(&mut server.state, "resume start", None);
                    drm.recheck.resumed(now());
                    server.state.forget_held_input();
                    drm.tracker.resume()
                }
            };
            let flips_refused = std::mem::take(&mut drm.flips_refused);
            tracing::info!(?event, ?steps, flips_refused, "session");
            for step in steps {
                let start = Instant::now();
                drm.run(step, &mut server.state);
                if drm.resume.is_some() {
                    let name = match step {
                        Step::ActivateDrm => "activate(true)",
                        Step::ResetDrmState => "DRM state reset",
                        Step::ResumeInput => "libinput restored",
                        Step::RedrawAll => "redraw (includes the first frame)",
                        _ => "pause step",
                    };
                    drm.timing_point(&mut server.state, name, Some(start.elapsed()));
                }
            }
        })
        .map_err(|err| err.error)?;
    Ok(())
}

/// The display being taken after waiting (taking.rs).
struct Taking<'a> {
    drm: &'a mut Drm,
    waiting: &'a mut Waiting,
    state: &'a mut Sash,
}

impl taking::Device for Taking<'_> {
    type Heads = (Vec<Head>, Start);

    fn is_master(&self) -> bool {
        is_master(&self.drm.device)
    }

    fn try_heads(&mut self) -> Result<Self::Heads, String> {
        self.drm.take_heads(self.waiting, self.state)
    }

    fn plan_again(&mut self) -> Result<(), String> {
        let kept = &self.state.settings.values;
        let planned =
            plan_heads(&self.drm.device, &self.drm.options, kept).map_err(|err| err.to_string())?;
        // The displays the shell has drawn for keep their outputs; the others' go once
        // the new ones are there (`tell`).
        let mut old = std::mem::take(&mut self.waiting.outputs);
        for p in &planned {
            let name = connector_name(&p.probed.info);
            let output = match old.iter().position(|output| output.name() == name) {
                Some(at) => old.remove(at),
                None => make_output(self.state, p, p.candidates[0]),
            };
            self.waiting.outputs.push(output);
        }
        self.waiting.outputs.append(&mut old);
        self.drm.planned = planned;
        self.waiting.reset = true;
        Ok(())
    }
}

/// The heads a frame failed on (taking.rs).
struct OnScreen<'a> {
    drm: &'a mut Drm,
    state: &'a mut Sash,
}

impl taking::Screen for OnScreen<'_> {
    fn first(&mut self) -> &mut FirstFlip {
        &mut self.drm.first
    }

    fn reset(&mut self) {
        self.drm.reset_display();
    }

    fn draw(&mut self) {
        for h in 0..self.drm.heads.len() {
            self.drm.render(h, self.state);
        }
    }

    fn recover(&mut self, failure: Failure) {
        self.drm.recover(failure, self.state);
    }
}

/// The start goes on without a display: the event loop serves the shell, nothing is
/// presented, and READY is said when that is done (waiting.rs).
fn start_waiting(drm: &Rc<RefCell<Drm>>, state: &mut Sash) -> Result<(), Box<dyn Error>> {
    // As after a pause: no steps are needed, nothing runs yet.
    let _ = drm.borrow_mut().tracker.pause();
    state.idle_session_active(false);
    state.set_output_dark(true);
    let this = Rc::downgrade(drm);
    let timer = Timer::from_duration(waiting::READY_WAIT);
    state
        .loop_handle
        .insert_source(timer, move |_, _, server| {
            if let Some(drm) = this.upgrade() {
                drm.borrow_mut().say_ready(true, &mut server.state);
            }
            TimeoutAction::Drop
        })
        .map_err(|err| err.error)?;
    Ok(())
}

fn session_while_waiting(drm: &Rc<RefCell<Drm>>, event: SessionEvent, state: &mut Sash) {
    tracing::info!(?event, "session, before the first frame");
    if let Some(waiting) = &mut drm.borrow_mut().waiting {
        match event {
            SessionEvent::PauseSession => waiting.turn.paused(),
            SessionEvent::ActivateSession => {
                waiting.turn.activated(now());
            }
        }
    }
    follow_input(drm, state);
    if state.fatal.is_none() {
        take_turn(drm, state);
    }
}

/// The input devices while waiting (waiting.rs): with the session, once the display lets it
/// wait.
fn follow_input(drm: &Rc<RefCell<Drm>>, state: &mut Sash) {
    let (step, libinput) = {
        let mut drm = drm.borrow_mut();
        let Some(waiting) = &mut drm.waiting else {
            return;
        };
        (waiting.turn.input(now()), drm.libinput.clone())
    };
    match (step, libinput) {
        (waiting::Input::Open, _) => open_input(drm, state),
        (waiting::Input::Suspend, Some(libinput)) => libinput.suspend(),
        (waiting::Input::Resume, Some(mut libinput)) => {
            if libinput.resume().is_err() {
                no_input(state, "libinput could not resume".into());
            }
        }
        _ => {}
    }
}

/// Takes the display if it is our turn, or asks again a little later (waiting.rs).
fn take_turn(drm: &Rc<RefCell<Drm>>, state: &mut Sash) {
    let next = {
        let drm = drm.borrow();
        let Some(waiting) = &drm.waiting else {
            return;
        };
        waiting.turn.next(now(), || is_master(&drm.device))
    };
    let failed = match next {
        waiting::Next::Wait => return,
        waiting::Next::AskAgain => None,
        waiting::Next::Take => {
            let taken = drm.borrow_mut().take_display_now(state);
            match taken {
                Ok(true) => {
                    // (These call back into the backend.)
                    state.update_night_light();
                    arm_hold(drm, state).err().map(|err| err.to_string())
                }
                // Lost again before a mode was chosen.
                Ok(false) => None,
                Err(err) => Some(err),
            }
        }
        waiting::Next::GiveUp => Some("the display was not given to this session".into()),
    };
    if let Some(err) = failed {
        tracing::error!(err, "the display could not be taken; exiting");
        state.fatal = Some(err);
        state.loop_signal.stop();
        return;
    }
    let mut borrowed = drm.borrow_mut();
    let Some(waiting) = &mut borrowed.waiting else {
        return;
    };
    if std::mem::replace(&mut waiting.asking, true) {
        return;
    }
    let this = Rc::downgrade(drm);
    let timer = Timer::from_duration(waiting::ASK);
    let armed = state.loop_handle.insert_source(timer, move |_, _, server| {
        if let Some(drm) = this.upgrade() {
            if let Some(waiting) = &mut drm.borrow_mut().waiting {
                waiting.asking = false;
            }
            follow_input(&drm, &mut server.state);
            if server.state.fatal.is_none() {
                take_turn(&drm, &mut server.state);
            }
        }
        TimeoutAction::Drop
    });
    if let Err(err) = armed {
        state.fatal = Some(format!("no timer to take the display: {err}"));
        state.loop_signal.stop();
    }
}

/// Opens every input device of the seat (about a third of a second through logind, on the
/// main loop: neither libinput nor libseat may be used from another thread meanwhile).
/// Without them nobody could even switch the VT, so a failure ends sash-wm cleanly, the
/// console restored. While the session is paused the devices cannot be opened: the resume
/// asks again.
fn open_input(drm: &Rc<RefCell<Drm>>, state: &mut Sash) {
    let start = Instant::now();
    let opened = {
        let mut drm = drm.borrow_mut();
        // (While waiting for the display it is asked for at the activation only.)
        if drm.tracker.is_paused() && drm.waiting.is_none() {
            drm.startup.input_later();
            return;
        }
        let session = LibinputSessionInterface::from(drm.session.clone());
        let mut libinput = Libinput::new_with_udev(session);
        match libinput.udev_assign_seat(&drm.seat) {
            Ok(()) => {
                drm.libinput = Some(libinput.clone());
                Ok(LibinputInputBackend::new(libinput))
            }
            Err(()) => Err(format!("libinput could not use seat {}", drm.seat)),
        }
    };
    let handle = state.loop_handle.clone();
    let result =
        opened.and_then(|input| insert_input(&handle, drm, input).map_err(|err| err.to_string()));
    match result {
        Ok(()) => {
            log_step(state, "input devices open", Some(start.elapsed()));
            drm.borrow_mut().keyboard_works();
        }
        Err(err) => no_input(state, err),
    }
}

/// The input devices could not be opened: sash-wm exits with `err`.
fn no_input(state: &mut Sash, err: String) {
    tracing::error!(err, "no input devices; exiting");
    state.fatal = Some(err);
    state.loop_signal.stop();
}

fn insert_input(
    handle: &LoopHandle<'static, Server>,
    drm: &Rc<RefCell<Drm>>,
    input_backend: LibinputInputBackend,
) -> Result<(), Box<dyn Error>> {
    let for_input = drm.clone();
    handle
        .insert_source(input_backend, move |event, _, server| {
            input_event(&for_input, event, server);
            // A connector re-check that waited for the input devices after a resume
            // runs once they are back.
            let mut drm = for_input.borrow_mut();
            if let Some(resume) = drm.resume.as_mut()
                && !std::mem::replace(&mut resume.input_back, true)
            {
                drm.timing_point(&mut server.state, "first input event", None);
            }
            if drm.recheck.input_back(now()) {
                drm.recheck_connectors(&mut server.state);
            }
        })
        .map_err(|err| err.error)?;
    Ok(())
}

/// One libinput event: device bookkeeping, or input for the compositor.
fn input_event(
    drm: &Rc<RefCell<Drm>>,
    event: InputEvent<LibinputInputBackend>,
    server: &mut Server,
) {
    let _timed = crate::stall::time(crate::stall::Part::Input);
    match event {
        InputEvent::DeviceAdded { mut device } => {
            let name = device.name().to_string();
            if drm.borrow_mut().devices.added(&mut device) {
                tracing::info!(name, "input device added");
            }
            record!(
                server.state,
                "input_device_added",
                "name" => name,
                "capabilities" => device_capabilities(&device),
            );
        }
        InputEvent::DeviceRemoved { device } => {
            if drm.borrow_mut().devices.removed(&device) {
                tracing::info!(name = device.name(), "input device removed");
            }
            record!(server.state, "input_device_removed", "name" => device.name());
        }
        event => server.state.handle_input(event),
    }
}

impl Drm {
    /// The head on `connector`, if it is driven.
    fn head_on(&self, connector: connector::Handle) -> Option<usize> {
        self.heads.iter().position(|h| h.connector == connector)
    }

    /// The monitor (state's index) head `h` shows.
    fn monitor_of(&self, h: usize, state: &Sash) -> Option<usize> {
        state.windows.monitor_of_output(&self.heads[h].output)
    }

    /// Head `h` shows nothing (or something again): the session lock is told (one head:
    /// the whole output, as before M2).
    fn mark_dark(&self, h: usize, state: &mut Sash, dark: bool) {
        if self.heads.len() == 1 {
            state.set_output_dark(dark);
        } else if let Some(m) = self.monitor_of(h, state) {
            state.set_monitor_dark(m, dark);
        }
    }

    /// READY to sash-dm, if it is time: the shell has drawn, or took too long (`late`).
    /// The login screen's picture is looked at now, right before it fades and sash-dm
    /// switches.
    fn say_ready(&mut self, late: bool, state: &mut Sash) {
        let Some(waiting) = &mut self.waiting else {
            return;
        };
        if !waiting.turn.say_ready(state.shell_picture(), late) {
            return;
        }
        // The login screen's picture (arrival.rs) is there by now, or not waited for again.
        state.arrival.get_mut().ready(Instant::now());
        if let Some(planned) = self.planned.first() {
            waiting.before = look_before(&self.device, planned);
        }
        log_step(state, "ready for the display", None);
        if let Some(handover) = &mut state.handover {
            handover.ready();
        }
    }

    /// The display is ours after waiting: the modes are tested, the heads made on the
    /// outputs the shell has drawn for, and the first frame drawn. False if it was lost
    /// again before that.
    fn take_display_now(&mut self, state: &mut Sash) -> Result<bool, String> {
        let Some(mut waiting) = self.waiting.take() else {
            return Ok(true);
        };
        let mut taking = Taking {
            drm: self,
            waiting: &mut waiting,
            state,
        };
        let (heads, how) = match taking::take(&mut taking)? {
            Taken::Ours(taken) => taken,
            Taken::Lost => {
                self.waiting = Some(waiting);
                return Ok(false);
            }
        };
        if state.arrival.get_mut().is_late(Instant::now()) {
            state.end_arrival();
        }
        self.heads = heads;
        self.first = FirstFlip::new(how, true);
        self.startup = Startup::new(now(), self.first.taken_over());
        if self.libinput.is_some() {
            self.startup.input_first();
        }
        let _ = self.tracker.resume();
        // (A display no mode of which passed beside the others stays dark.)
        let lit: Vec<Output> = self.heads.iter().map(|head| head.output.clone()).collect();
        taking::tell(state, &waiting.outputs, &lit);
        self.settings_learn_all(state);
        for h in 0..self.heads.len() {
            let dim = state.ramp_brightness(&self.heads[h].name);
            self.heads[h].gamma.dim = Some(dim).filter(|&p| p < 100);
        }
        log_step(state, "display taken", None);
        for h in 0..self.heads.len() {
            self.render(h, state);
        }
        if waiting.recheck {
            self.recheck.resumed(now());
            self.device_changed(state);
        }
        Ok(true)
    }

    /// On an error the device is paused before anything made is dropped, so the display
    /// stays as it is.
    fn take_heads(
        &mut self,
        waiting: &Waiting,
        state: &mut Sash,
    ) -> Result<(Vec<Head>, Start), String> {
        if let Err(err) = self.device.activate(false) {
            self.device.pause();
            return Err(format!("the DRM device could not be taken: {err}"));
        }
        #[cfg(debug_assertions)]
        let faults = &self.faults;
        #[cfg(debug_assertions)]
        let fault = |name: &str, mode: &Mode| injected_fault(faults, name, mode);
        #[cfg(not(debug_assertions))]
        let fault = |_: &str, _: &Mode| Ok(());
        let (lit, combined_tests) = choose_heads(&mut self.device, &self.planned, &fault)?;
        self.combined_tests = combined_tests;
        let how = if waiting.reset {
            reset_display(
                &mut self.device,
                "the display could not be taken as planned",
            )
        } else {
            let before = waiting.before.as_ref();
            take_display(&mut self.device, &self.planned, &lit, before)
        };
        let how = match how {
            Ok(how) => how,
            Err(err) => {
                self.device.pause();
                return Err(err);
            }
        };
        let formats = self.renderer.egl_context().dmabuf_render_formats().clone();
        let mut heads = Vec::new();
        for (i, surface, mode) in lit {
            let output = waiting.outputs[i].clone();
            let wanted: smithay::output::Mode = mode.into();
            if output.current_mode() != Some(wanted) {
                // Not the mode tried first.
                output::set_mode(&output, wanted);
                if let Some(m) = state.windows.monitor_of_output(&output) {
                    state.set_monitor_area(m, output::logical_size(&output));
                }
            }
            let (p, formats) = (&self.planned[i], formats.clone());
            match make_head(p, surface, mode, output, &self.gbm, formats, &self.device) {
                Ok(head) => heads.push(head),
                Err(err) => {
                    self.device.pause();
                    return Err(err);
                }
            }
        }
        Ok((heads, how))
    }

    /// The first page flip onto the login screen's picture has to come within FIRST_FLIP;
    /// else the display is turned off and on, once.
    fn arm_first_flip(&mut self, state: &mut Sash) {
        let this = self.this.clone();
        let timer = Timer::from_duration(FIRST_FLIP);
        let armed = state.loop_handle.insert_source(timer, move |_, _, server| {
            if let Some(drm) = this.upgrade() {
                let mut drm = drm.borrow_mut();
                let paused = drm.tracker.is_paused();
                let state = &mut server.state;
                taking::late(
                    &mut OnScreen {
                        drm: &mut drm,
                        state,
                    },
                    paused,
                );
            }
            TimeoutAction::Drop
        });
        if let Err(err) = armed {
            // The flip watchdog still does it, later.
            tracing::warn!(%err, "no timer for the first page flip");
        }
    }

    /// A udev change event of the DRM device: the connectors are checked a little later,
    /// after waiting if the display is not ours yet.
    fn device_changed(&mut self, state: &mut Sash) {
        if let Some(waiting) = &mut self.waiting {
            waiting.recheck = true;
        } else if let Some(at) = self.recheck.changed(now()) {
            self.arm_recheck(at, state);
        }
    }

    /// The login is over and its last picture stays (greeter.rs): a display plugged or
    /// unplugged under it ends the login screen, so that the desktop starts afresh.
    fn recheck_after_login(&mut self, probed: &[ConnectorInfo], state: &mut Sash) {
        let driven = self.driven();
        let changed = heads::arrivals(&driven, probed)
            .into_iter()
            .chain(heads::departures(&driven, probed))
            .any(|action| !matches!(action, heads::Action::Changed(_)));
        if changed && !self.tracker.is_paused() {
            tracing::info!("the displays changed; the login screen stops");
            state.stop_greeter_mode();
        }
    }

    /// Frames asked for (the redraw ping): one head draws whenever anything asks, as
    /// before M2; with several, each head whose monitor was asked for.
    fn redraws_wanted(&mut self, state: &mut Sash) {
        if self.waiting.is_some() {
            self.say_ready(false, state);
            return;
        }
        let single = self.heads.len() == 1;
        for h in 0..self.heads.len() {
            let wanted = match self.monitor_of(h, state) {
                Some(m) => state.take_redraw_on(m) || single,
                None => single,
            };
            if wanted {
                let next = self.heads[h].pacer.want_frame(now());
                self.follow(h, next, state);
            }
        }
    }

    /// What Settings is told about every display at the start: the heads', or, while
    /// waiting for the display, the planned ones'.
    fn settings_learn_all(&mut self, state: &mut Sash) {
        if self.waiting.is_some() {
            for p in &self.planned {
                learn_display(state, &p.probed.info, &p.candidates[0]);
            }
            return;
        }
        for h in 0..self.heads.len() {
            let on = self.heads[h].connector;
            if let Some(i) = self.planned.iter().position(|p| p.probed.handle == on) {
                let info = &self.planned[i].probed.info;
                self.heads[h].offered = learn_display(state, info, &self.heads[h].mode);
            }
        }
    }

    /// What Settings is told about head `h`'s display (display_mode.rs): its modes, the
    /// one in use, the recommended one, the connector's kind and the panel's size.
    fn settings_learn(&mut self, h: usize, info: &connector::Info, state: &mut Sash) {
        self.heads[h].offered = learn_display(state, info, &self.heads[h].mode);
    }

    /// Renders a frame of head `h` if anything changed and queues it for its next page
    /// flip.
    fn render(&mut self, h: usize, state: &mut Sash) {
        if !self.heads[h].pacer.is_active() || state.keeps_picture() {
            return;
        }
        // After a failed frame the retry timer draws the next one, in full (M11a: the
        // backoff holds whatever asks for frames meanwhile; found in the VM when the
        // shell's first commits ran frames into the rebuild and give-up early).
        if self.retry_armed {
            return;
        }
        if self.startup.is_running() && !self.first_frame_may_go(state) {
            return;
        }
        let Some(m) = self.monitor_of(h, state) else {
            return;
        };
        // The login is over: only a picture that fades is drawn (farewell.rs).
        let over = state.login_is_over();
        if over && !state.farewell_draws(m) {
            return;
        }
        if std::mem::take(&mut self.heads[h].modeset_pending) {
            self.force_modeset(h);
        }
        let _timed = crate::stall::time(crate::stall::Part::Frames);
        state.flush_pending_arrange();
        let start = Instant::now();
        // The pacer's schedule counts from the start of rendering, not its end.
        let started = now();
        state.frame_started();
        record!(state, "frame_start");
        let first_after_resume = self
            .resume
            .as_mut()
            .is_some_and(|r| !std::mem::replace(&mut r.frame_started, true));
        if first_after_resume {
            self.timing_point(state, "first frame start", None);
        }
        let single = self.heads.len() == 1;
        let scale = output::scale_of(&self.heads[h].output);
        // The cursor only on the head under the pointer (its cursor plane follows).
        let mut elements = Vec::new();
        if !over && (single || state.pointer_monitor() == m) {
            elements.extend(render::monitor_cursor_elements(
                state,
                &mut self.renderer,
                m,
                scale,
            ));
            let _view = state.windows.view(m);
            elements.extend(render::arrow_element(
                state,
                &mut self.renderer,
                &self.arrow,
                scale,
            ));
        }
        #[cfg(feature = "debug-record")]
        let cursor_shown = !elements.is_empty();
        elements.extend(render::monitor_elements(
            state,
            &mut self.renderer,
            m,
            scale,
        ));
        if over && elements.is_empty() {
            // It cannot be drawn: what is on the display stays.
            state.end_farewell();
            return;
        }
        let locked_drawn = state.take_lock_drawn_on(m);
        let result = self.heads[h].compositor.render_frame(
            &mut self.renderer,
            &elements,
            render::clear_color(state),
            FrameFlags::DEFAULT,
        );
        let drawn = start.elapsed();
        #[cfg(feature = "debug-record")]
        let cursor_on_plane = result.as_ref().is_ok_and(|f| f.cursor_element.is_some());
        #[cfg(feature = "debug-record")]
        let cursor = match (cursor_shown, cursor_on_plane) {
            (false, _) => "hidden",
            (true, true) => "plane",
            (true, false) => "composited",
        };
        // Nothing changed on screen: what is there already is this frame.
        let unchanged = result.as_ref().is_ok_and(|f| f.is_empty);
        let outcome: Result<bool, Failure> = match result {
            Ok(frame) if frame.is_empty => Ok(false),
            Ok(frame) => match self.injected_fault() {
                Some(failure) => Err(failure),
                None => {
                    // Without a fence the kernel can wait for (software drawing, an older
                    // driver) the frame is finished first: else the display shows it half
                    // drawn (seen in the test guest, 2026-12-25).
                    if frame.needs_sync()
                        && let PrimaryPlaneElement::Swapchain(drawn) = &frame.primary_element
                        && drawn.sync.wait().is_err()
                    {
                        tracing::warn!("waiting for the drawing was interrupted");
                    }
                    let feedback = self.presentation_feedback(h, m, state);
                    match self.heads[h].compositor.queue_frame(Some(feedback)) {
                        Ok(()) => Ok(true),
                        Err(FrameError::DrmError(DrmError::Access(access)))
                            if master_gone(&access.source) =>
                        {
                            // The session is pausing and DRM master is already gone: an
                            // expected race, counted and logged with the session event.
                            self.flips_refused += 1;
                            tracing::debug!(err = %access.source, "page flip refused: DRM master gone");
                            Ok(false)
                        }
                        Err(FrameError::DrmError(DrmError::DeviceInactive)) => Ok(false),
                        Err(err) => {
                            tracing::warn!(connector = self.heads[h].name, %err, "queueing the frame failed");
                            Err(Failure::Frame)
                        }
                    }
                }
            },
            Err(err) => {
                tracing::warn!(connector = self.heads[h].name, %err, "rendering failed");
                Err(if recovery::context_lost(&err) {
                    Failure::ContextLost
                } else {
                    Failure::Frame
                })
            }
        };
        let queued = outcome == Ok(true);
        if queued {
            if self.startup.drew() {
                log_step(state, "first frame committed", Some(start.elapsed()));
                if self.first.timed() {
                    self.arm_first_flip(state);
                }
            }
            self.heads[h].watchdog.queued(now());
            self.arm_watchdog(h, state);
        }
        let committed = start.elapsed().saturating_sub(drawn);
        if first_after_resume {
            self.timing_point(state, "first frame drawn", Some(drawn));
            self.timing_point(state, "first frame committed (modeset)", Some(committed));
        }
        self.heads[h].pacer.rendered(queued, started);
        state.schedule_cursor_animation();
        #[cfg(feature = "debug-record")]
        self.record_frame(
            h,
            m,
            state,
            queued,
            cursor,
            start.elapsed(),
            (drawn, committed),
        );
        // Screenshots asked for since the last frame (screenshot.rs): drawn offscreen
        // on the same renderer, between frames; nothing reaches the screen.
        // Upright (Orientation): the picture is drawn in the layout's orientation.
        let size = output::physical_size(&self.heads[h].output);
        if m == 0 {
            crate::screenshot::serve(state, &mut self.renderer, size);
        } else {
            crate::screenshot::serve_on(state, &mut self.renderer, size, m);
        }
        if queued {
            self.heads[h].queued = Some(QueuedFrame {
                render_us: start.elapsed().as_micros() as u64,
                input_since: state.windows.input_pending_since.take(),
                locked: locked_drawn,
            });
        } else if outcome.is_ok() {
            if unchanged && locked_drawn {
                state.lock_frame_presented_on(m, true);
            }
            if unchanged {
                state.farewell_flipped(state.windows.monitor(m).id);
                // The rising picture's last frame: no flip comes to look for it.
                self.want_input(state);
            }
            self.idle_frame_callbacks(h, state);
        }
        // (A failed frame showed nothing: the callbacks come with the one that is.)
        if let Err(failure) = outcome {
            self.renderer_failed(failure, state);
        }
    }

    /// The keys that switch the VT work: the input devices are open and the event loop has
    /// gone round since. From here on nothing ends sash-wm for being slow.
    fn keyboard_works(&mut self) {
        if self.hold_over
            && self.libinput.is_some()
            && let Some(guard) = self.guard.take()
        {
            guard.done();
        }
    }

    /// Whether the first frame may be drawn, or waits for the shell (startup.rs).
    fn first_frame_may_go(&mut self, state: &Sash) -> bool {
        let picture = state.shell_picture();
        if self.startup.shell_drew(picture) {
            log_step(state, "the shell has drawn", None);
        }
        let held = self.startup.is_holding();
        let go = self.startup.may_draw(picture, now());
        if held && go {
            tracing::info!(?picture, "the first frame waits no longer");
        }
        go
    }

    /// Has the input devices opened if it is time (startup.rs), by a timer: what this
    /// turn of the event loop has for the clients goes out first.
    fn want_input(&mut self, state: &mut Sash) {
        if !self.startup.is_running() {
            return;
        }
        let paused = self.tracker.is_paused();
        // The login screen's picture rises first: nothing moves while they are opened.
        let rises = state.arrival.get_mut().is_moving(Instant::now());
        let picture = if rises {
            Picture::Nothing
        } else {
            state.shell_picture()
        };
        if !self.startup.open_input(picture, paused, now()) {
            return;
        }
        let this = self.this.clone();
        let inserted = state
            .loop_handle
            .insert_source(Timer::immediate(), move |_, _, server| {
                if let Some(drm) = this.upgrade() {
                    open_input(&drm, &mut server.state);
                }
                TimeoutAction::Drop
            });
        if let Err(err) = inserted {
            no_input(state, format!("no timer for the input devices: {err}"));
        }
    }

    /// The first frame did not get onto the display as it was found: every output off
    /// and everything from the start, as without a takeover.
    fn reset_display(&mut self) {
        // Clearing also forgets a frame whose flip never came. A driver may refuse it
        // while something Smithay does not know of is on the CRTC (the console's picture):
        // it is done again after the reset has turned that off.
        let mut refused = Vec::new();
        for head in &mut self.heads {
            refused.push(head.compositor.clear().is_err());
            head.queued = None;
        }
        if let Err(err) = self.device.reset_state() {
            tracing::warn!(%err, "DRM state reset failed");
        }
        for (head, refused) in self.heads.iter_mut().zip(refused) {
            if refused && let Err(err) = head.compositor.clear() {
                tracing::warn!(%err, "clearing the CRTC failed");
            }
            if let Err(err) = head.compositor.reset_state() {
                tracing::warn!(%err, "DRM state reset failed");
            }
            head.compositor.reset_buffers();
            head.gamma.reset();
            // (A flip it waited for does not come any more.)
            head.watchdog.reset();
        }
    }

    /// Debug builds: the fault injected into this frame, if any.
    fn injected_fault(&mut self) -> Option<Failure> {
        #[cfg(debug_assertions)]
        match self.render_faults.swap() {
            Some(Injected::Fail) => return Some(Failure::Frame),
            Some(Injected::ContextLost) => return Some(Failure::ContextLost),
            None => {}
        }
        None
    }

    /// A frame failed: retry later, rebuild the renderer, or give up (recovery.rs).
    fn renderer_failed(&mut self, failure: Failure, state: &mut Sash) {
        if state.login_is_over() {
            // Nothing is drawn any more; what is on the display stays.
            return;
        }
        taking::failed(&mut OnScreen { drm: self, state }, failure);
    }

    /// Later, with a new renderer, or never (recovery.rs).
    fn recover(&mut self, failure: Failure, state: &mut Sash) {
        let next = self.recovery.failed(failure, now());
        tracing::warn!(?failure, ?next, "renderer failure");
        record!(
            state,
            "renderer_failure",
            "failure" => format!("{failure:?}"),
            "next" => format!("{next:?}"),
        );
        match next {
            recovery::Next::RetryIn(delay) => self.arm_retry(delay, state),
            recovery::Next::RebuildThenRetryIn(delay) => match self.rebuild_renderer() {
                Ok(()) => {
                    tracing::warn!("renderer rebuilt");
                    record!(state, "renderer_rebuilt");
                    self.arm_retry(delay, state);
                }
                Err(err) => give_up(state, &format!("rebuilding the renderer failed: {err}")),
            },
            recovery::Next::GiveUp(reason) => give_up(state, reason),
        }
    }

    /// A new EGL context and renderer on the same display; every head's buffers are
    /// reset, so the next frames are drawn in full. Windows' buffers and the cursor are
    /// imported into the new renderer as they are drawn: no client has to commit.
    fn rebuild_renderer(&mut self) -> Result<(), String> {
        let context = context(&self.egl_display).map_err(|e| e.to_string())?;
        let renderer = unsafe { GlesRenderer::new(context) }.map_err(|e| e.to_string())?;
        self.renderer = renderer;
        for head in &mut self.heads {
            head.compositor.reset_buffers();
        }
        Ok(())
    }

    /// The failed frame is tried again after `delay` (a timer, never a frame callback),
    /// drawn in full on every head. While the session is paused the resume redraws
    /// instead.
    fn arm_retry(&mut self, delay: Duration, state: &mut Sash) {
        if self.retry_armed {
            return;
        }
        let this = self.this.clone();
        let inserted =
            state
                .loop_handle
                .insert_source(Timer::from_duration(delay), move |_, _, server| {
                    if let Some(drm) = this.upgrade() {
                        let mut drm = drm.borrow_mut();
                        drm.retry_armed = false;
                        let mut announced = false;
                        for h in 0..drm.heads.len() {
                            if !drm.heads[h].pacer.is_active() {
                                continue;
                            }
                            if !std::mem::replace(&mut announced, true) {
                                tracing::info!("renderer retry");
                                record!(server.state, "renderer_retry");
                            }
                            drm.heads[h].compositor.reset_buffers();
                            drm.render(h, &mut server.state);
                        }
                    }
                    TimeoutAction::Drop
                });
        self.retry_armed = inserted.is_ok();
    }

    /// Checks head `h`'s flip watchdog while a frame waits for its flip.
    fn arm_watchdog(&mut self, h: usize, state: &mut Sash) {
        if self.heads[h].watchdog_armed {
            return;
        }
        let this = self.this.clone();
        let connector = self.heads[h].connector;
        let inserted = state.loop_handle.insert_source(
            Timer::from_duration(recovery::WATCHDOG / 4),
            move |_, _, server| {
                let Some(drm) = this.upgrade() else {
                    return TimeoutAction::Drop;
                };
                let mut drm = drm.borrow_mut();
                let Some(h) = drm.head_on(connector) else {
                    return TimeoutAction::Drop;
                };
                let expected = drm.heads[h].pacer.is_active();
                if drm.heads[h].watchdog.fired(now(), expected) {
                    drm.heads[h].watchdog_armed = false;
                    tracing::warn!(connector = drm.heads[h].name, "no page flip for 2 s");
                    record!(server.state, "flip_watchdog");
                    drm.renderer_failed(Failure::Watchdog, &mut server.state);
                    return TimeoutAction::Drop;
                }
                if drm.heads[h].watchdog.waiting() {
                    TimeoutAction::ToDuration(recovery::WATCHDOG / 4)
                } else {
                    drm.heads[h].watchdog_armed = false;
                    TimeoutAction::Drop
                }
            },
        );
        self.heads[h].watchdog_armed = inserted.is_ok();
    }

    /// Debug recording: the frame's end (where the cursor went), the counters, and a
    /// screenshot if one is due (the primary's frames).
    #[cfg(feature = "debug-record")]
    #[expect(clippy::too_many_arguments, reason = "one frame's facts")]
    fn record_frame(
        &mut self,
        h: usize,
        m: usize,
        state: &mut Sash,
        queued: bool,
        cursor: &'static str,
        took: Duration,
        (drawn, committed): (Duration, Duration),
    ) {
        if state.recorder.is_none() {
            return;
        }
        let pointer = state.seat.get_pointer().map(|p| p.current_location());
        if let Some(recorder) = state.recorder.as_mut() {
            if queued {
                crate::record::Counters::bump(&recorder.counters.frames_rendered);
                if let Some(p) = pointer.filter(|_| cursor != "hidden") {
                    recorder.cursor_drawn((p.x.round() as i32, p.y.round() as i32));
                }
                recorder.cursor_path(cursor);
            }
            recorder.push(
                "frame_end",
                vec![
                    ("queued", queued.into()),
                    ("render_us", (took.as_micros() as u64).into()),
                    ("draw_us", (drawn.as_micros() as u64).into()),
                    ("commit_us", (committed.as_micros() as u64).into()),
                    ("cursor", cursor.into()),
                    ("unpaced", self.heads[h].pacer.is_unpaced().into()),
                ],
            );
        }
        if m == 0 {
            let size = output::physical_size(&self.heads[h].output);
            crate::record::after_frame(state, &mut self.renderer, size);
        }
    }

    /// Nothing new went on screen: clients still get their frame callbacks, one refresh
    /// later (sending them at once would let a client that commits on every callback
    /// spin).
    fn idle_frame_callbacks(&self, h: usize, state: &mut Sash) {
        let head = &self.heads[h];
        if head.idle_callbacks.replace(true) {
            return;
        }
        let pending = head.idle_callbacks.clone();
        let output = head.output.clone();
        let timer = Timer::from_duration(head.refresh);
        let inserted = state.loop_handle.insert_source(timer, move |_, _, server| {
            pending.set(false);
            server.state.frame_presented(&output);
            TimeoutAction::Drop
        });
        if inserted.is_err() {
            head.idle_callbacks.set(false);
            state.frame_presented(&head.output);
        }
    }

    /// Presentation-time feedback of every surface shown in this frame of head `h`.
    fn presentation_feedback(
        &self,
        h: usize,
        m: usize,
        state: &Sash,
    ) -> OutputPresentationFeedback {
        let mut feedback = OutputPresentationFeedback::new(&self.heads[h].output);
        // While the session lock is active only the lock surface is shown.
        if state.session_lock.active() {
            let surface = if self.heads.len() == 1 {
                state.lock_keyboard_target()
            } else {
                state.lock_surface_on(m)
            };
            if let Some(surface) = surface {
                take_presentation_feedback_surface_tree(
                    &surface,
                    &mut feedback,
                    surface_primary_scanout_output,
                    |_, _| wp_presentation_feedback::Kind::Vsync,
                );
            }
            return feedback;
        }
        for window in state.space.elements() {
            if let Some(surface) = crate::xwayland::surface_of(window) {
                take_presentation_feedback_surface_tree(
                    &surface,
                    &mut feedback,
                    surface_primary_scanout_output,
                    |_, _| wp_presentation_feedback::Kind::Vsync,
                );
            }
        }
        feedback
    }

    /// The frame queued on `crtc` is on screen.
    fn flip_complete(
        &mut self,
        crtc: crtc::Handle,
        state: &mut Sash,
        metadata: Option<DrmEventMetadata>,
    ) {
        let Some(h) = self
            .heads
            .iter()
            .position(|head| head.compositor.crtc() == crtc)
        else {
            return;
        };
        // Debug builds: flips swallowed on request (the watchdog's test).
        #[cfg(debug_assertions)]
        if self.render_faults.flips_stopped() {
            return;
        }
        self.heads[h].watchdog.flipped();
        self.first.flipped();
        if let Some(m) = self.monitor_of(h, state) {
            let id = state.windows.monitor(m).id;
            state.arrival_flipped(id);
            state.farewell_flipped(id);
        }
        if self.startup.flipped() {
            log_step(state, "first frame on the display", None);
            if let Some(handover) = &mut state.handover {
                handover.shown();
            }
        }
        if self.recovery.active() {
            tracing::info!("renderer recovered");
            record!(state, "renderer_recovered");
        }
        self.recovery.succeeded();
        if let Some(resume) = self.resume.as_mut()
            && !std::mem::replace(&mut resume.flipped, true)
        {
            self.timing_point(state, "first flip", None);
        }
        #[cfg(feature = "debug-record")]
        let metadata_present = metadata.is_some();
        let (time, sequence) = match metadata {
            Some(DrmEventMetadata {
                time: DrmEventTime::Monotonic(time),
                sequence,
            }) => (time, sequence as u64),
            _ => (now(), 0),
        };
        let refresh = self.heads[h].refresh;
        match self.heads[h].compositor.frame_submitted() {
            Ok(Some(Some(mut feedback))) => {
                feedback.presented::<_, Monotonic>(
                    time,
                    Refresh::Fixed(refresh),
                    sequence,
                    wp_presentation_feedback::Kind::Vsync
                        | wp_presentation_feedback::Kind::HwClock
                        | wp_presentation_feedback::Kind::HwCompletion,
                );
            }
            Ok(_) => {}
            Err(err) => tracing::warn!(%err, "page flip completion failed"),
        }
        let flipped = self.heads[h].queued.take();
        // The screen went off while this frame waited: off now, between flips. If that
        // fails the screen stays on and is drawn again (never a stale frame left up).
        if std::mem::take(&mut self.heads[h].blank_after_flip) && !self.turn_crtc_off(h) {
            self.heads[h].pacer.set_blanked(false);
            let dark = self.tracker.is_paused() || !self.heads[h].pacer.is_connected();
            self.mark_dark(h, state, dark);
            state.idle_screen_stayed_on();
        }
        // Between flips: a ramp waiting for one goes on now.
        self.apply_gamma(h);
        let m = self.monitor_of(h, state);
        if let (Some(frame), Some(m)) = (&flipped, m) {
            state.lock_frame_presented_on(m, frame.locked);
        }
        if let Some(frame) = flipped {
            // The frame is on screen now: from the input it shows to here is what the
            // user waited.
            let input_to_frame_us = frame.input_since.map(|t| t.elapsed().as_micros() as u64);
            tracing::debug!(
                frame_time_us = frame.render_us,
                render_us = frame.render_us,
                input_to_frame_us,
                "frame"
            );
        }
        let output = self.heads[h].output.clone();
        state.frame_presented(&output);
        #[cfg(feature = "debug-record")]
        if let Some(recorder) = &state.recorder {
            crate::record::Counters::bump(&recorder.counters.flips_completed);
        }
        record!(
            state,
            "flip_complete",
            "kernel_time_us" => time.as_micros() as u64,
            "sequence" => sequence,
            "kernel_timestamp" => metadata_present,
        );
        let head = &mut self.heads[h];
        let next = head.pacer.flip_complete(time, now());
        match head.pacer.take_change() {
            Some(true) => tracing::info!(
                connector = head.name,
                refresh_us = head.refresh.as_micros() as u64,
                "page flips complete without vblank pacing; rendering is capped at the refresh rate"
            ),
            Some(false) => tracing::info!(
                connector = head.name,
                refresh_us = head.refresh.as_micros() as u64,
                "modeset or resume: flip pacing is classified again from the start (cap off)"
            ),
            None => {}
        }
        self.follow(h, next, state);
        self.want_input(state);
    }

    /// Does what head `h`'s pacer says: render now, at a later time (a timer), or
    /// nothing.
    fn follow(&mut self, h: usize, next: Next, state: &mut Sash) {
        match next {
            Next::Render => self.render(h, state),
            Next::RenderAt(at) => self.arm_cap_timer(h, at, state),
            Next::Wait => {}
        }
    }

    /// A timing point (recorder event `resume_step` and a debug line): the time since
    /// the last resume, if any, and how long the step took, if it is one.
    #[cfg_attr(not(feature = "debug-record"), expect(unused_variables))]
    fn timing_point(&self, state: &mut Sash, step: &'static str, took: Option<Duration>) {
        let since = self
            .resume
            .as_ref()
            .map(|r| r.at.elapsed().as_micros() as u64);
        let took = took.map(|t| t.as_micros() as u64);
        tracing::debug!(step, since_resume_us = ?since, took_us = ?took, "timing");
        record!(
            state,
            "resume_step",
            "step" => step,
            "since_resume_us" => since,
            "took_us" => took,
        );
    }

    /// Arms the timer for a merged connector re-check (recheck.rs) at `at`.
    fn arm_recheck(&mut self, at: Duration, state: &mut Sash) {
        let this = self.this.clone();
        let timer = Timer::from_duration(at.saturating_sub(now()));
        let inserted = state.loop_handle.insert_source(timer, move |_, _, server| {
            if let Some(drm) = this.upgrade() {
                let mut drm = drm.borrow_mut();
                // A probe holds everything up: not while the login screen's picture rises.
                if server.state.arrival.get_mut().is_moving(Instant::now()) {
                    drm.arm_recheck(now() + recheck::RISING, &mut server.state);
                    return TimeoutAction::Drop;
                }
                match drm.recheck.fired(now()) {
                    recheck::Fired::Run => drm.recheck_connectors(&mut server.state),
                    recheck::Fired::WaitUntil(at) => drm.arm_recheck(at, &mut server.state),
                    recheck::Fired::Nothing => {}
                }
            }
            TimeoutAction::Drop
        });
        if let Err(err) = inserted {
            // No timer: re-check now rather than not at all.
            tracing::warn!(%err, "no timer for the connector re-check");
            if self.recheck.fired(at) == recheck::Fired::Run {
                self.recheck_connectors(state);
            }
        }
    }

    /// Renders head `h` at `at` (the refresh-rate cap). One timer at a time per head.
    fn arm_cap_timer(&mut self, h: usize, at: Duration, state: &mut Sash) {
        if self.heads[h].cap_timer {
            return;
        }
        let this = self.this.clone();
        let connector = self.heads[h].connector;
        let timer = Timer::from_duration(at.saturating_sub(now()));
        let inserted = state.loop_handle.insert_source(timer, move |_, _, server| {
            if let Some(drm) = this.upgrade() {
                let mut drm = drm.borrow_mut();
                if let Some(h) = drm.head_on(connector) {
                    drm.heads[h].cap_timer = false;
                    let next = drm.heads[h].pacer.timer_fired(now());
                    drm.follow(h, next, &mut server.state);
                }
            }
            TimeoutAction::Drop
        });
        match inserted {
            Ok(_) => self.heads[h].cap_timer = true,
            // No timer: render now rather than not at all.
            Err(_) => self.render(h, state),
        }
    }

    /// Udev change events on the DRM device (merged): every connector is probed again
    /// and heads.rs says what changed (multi-monitor M3). New displays get a head; a
    /// display back on a dark head gets a full modeset; a head whose display is gone is
    /// removed while another one is lit, else kept dark (rendering stops, windows stay).
    fn recheck_connectors(&mut self, state: &mut Sash) {
        let probe_started = Instant::now();
        let probed = probe(&self.device, true);
        self.timing_point(state, "connector re-check", Some(probe_started.elapsed()));
        let probed = match probed {
            Ok(probed) => probed,
            Err(err) => {
                tracing::warn!(%err, "could not probe the connectors after a udev event");
                return;
            }
        };
        let seen: Vec<ConnectorInfo> = probed.iter().map(|p| p.seen.clone()).collect();
        if state.login_is_over() {
            self.recheck_after_login(&seen, state);
            return;
        }
        for head in &self.heads {
            let found = probed.iter().find(|p| p.handle == head.connector);
            let offers_mode =
                found.is_some_and(|p| p.info.modes().iter().any(|m| same_timings(m, &head.mode)));
            tracing::info!(
                connector = head.name,
                state = ?found.map(|p| p.info.state()),
                modes = found.map_or(0, |p| p.info.modes().len()),
                offers_mode,
                was_connected = head.pacer.is_connected(),
                "connector probed"
            );
            if let Some(p) =
                found.filter(|p| !offers_mode && p.info.state() == connector::State::Connected)
            {
                // What the display offers at the same size, to see why it does not match.
                for mode in p
                    .info
                    .modes()
                    .iter()
                    .filter(|m| m.size() == head.mode.size())
                {
                    tracing::info!(timings = ?mode, "offered at the same size");
                }
            }
        }
        let find = |id: u32| probed.iter().find(|p| u32::from(p.handle) == id);
        for action in heads::arrivals(&self.driven(), &seen) {
            match action {
                heads::Action::Add(id) => {
                    if let Some(p) = find(id) {
                        self.add_head(p, state);
                    }
                }
                heads::Action::Reconnect(id) => {
                    if let (Some(p), Some(h)) = (find(id), self.head_by_id(id)) {
                        self.reconnect(h, &p.info, state);
                    }
                }
                heads::Action::Changed(id) => {
                    if let (Some(p), Some(h)) = (find(id), self.head_by_id(id)) {
                        self.display_changed(h, &p.info, state);
                    }
                }
                _ => {}
            }
        }
        for action in heads::departures(&self.driven(), &seen) {
            match action {
                heads::Action::Remove(id) => {
                    if let Some(h) = self.head_by_id(id) {
                        self.remove_head(h, state);
                    }
                }
                heads::Action::Disconnect(id) => {
                    if let Some(h) = self.head_by_id(id) {
                        self.disconnect(h, state);
                    }
                }
                _ => {}
            }
        }
    }

    fn head_by_id(&self, id: u32) -> Option<usize> {
        self.heads
            .iter()
            .position(|head| u32::from(head.connector) == id)
    }

    /// The heads as heads.rs sees them.
    fn driven(&self) -> Vec<heads::Driven> {
        self.heads
            .iter()
            .map(|head| heads::Driven {
                id: u32::from(head.connector),
                connected: head.pacer.is_connected(),
                mode: mode_info(&head.mode),
                size_mm: head.size_mm,
            })
            .collect()
    }

    /// Head `h`'s display is gone and no other head is lit: rendering stops, windows
    /// and the output stay (as before M3).
    fn disconnect(&mut self, h: usize, state: &mut Sash) {
        tracing::info!(
            connector = self.heads[h].name,
            "display disconnected: rendering stops, windows are kept"
        );
        self.heads[h].pacer.set_connected(false);
        self.heads[h].queued = None;
        self.mark_dark(h, state, true);
    }

    /// Head `h`'s display is gone and another head is lit: its output is removed (its
    /// workspaces move to the primary, monitors.rs) and its CRTC turned off.
    fn remove_head(&mut self, h: usize, state: &mut Sash) {
        tracing::info!(
            connector = self.heads[h].name,
            "display unplugged: its output is removed"
        );
        let output = self.heads[h].output.clone();
        if !output::remove(state, &output) {
            // The last monitor (not expected while another head is lit): kept dark.
            self.disconnect(h, state);
            return;
        }
        let head = self.heads.remove(h);
        if let Err(err) = head.compositor.surface().clear() {
            tracing::debug!(%err, "clearing the unplugged display's CRTC failed");
        }
    }

    /// A display connected where no head is: a head with a free CRTC, the kept mode or
    /// the M9 rule's candidates (each tested on its own and with the lit heads), and an
    /// output (monitors.rs brings back its workspaces). Logged and left dark if no CRTC
    /// is free or no mode passes.
    fn add_head(&mut self, p: &Probed, state: &mut Sash) {
        let name = connector_name(&p.info);
        let kept: Vec<(u32, u32)> = self
            .heads
            .iter()
            .map(|head| (u32::from(head.connector), u32::from(head.compositor.crtc())))
            .collect();
        let possible: Vec<u32> = possible_crtcs(&self.device, &p.info)
            .into_iter()
            .map(u32::from)
            .collect();
        let crtc = heads::assign_crtcs(&[(u32::from(p.handle), possible)], &kept)[0]
            .and_then(crtc_handle(&self.device));
        let Some(crtc) = crtc else {
            tracing::warn!(
                connector = name,
                "a display was connected, but no CRTC is free for it"
            );
            return;
        };
        let mut candidates: Vec<Mode> = mode::candidates(&p.seen)
            .iter()
            .map(|&i| p.info.modes()[i])
            .collect();
        if let Some(mode) = kept_mode_of(&p.info, &state.kept_mode(&name)) {
            candidates.insert(0, mode);
        }
        if candidates.is_empty() {
            tracing::warn!(
                connector = name,
                "a display was connected with no usable mode"
            );
            return;
        }
        tracing::info!(
            connector = name,
            candidates = ?candidates.iter().map(mode_name).collect::<Vec<_>>(),
            "a display was connected: mode candidates"
        );
        let surface = match self.device.create_surface(crtc, candidates[0], &[p.handle]) {
            Ok(surface) => surface,
            Err(err) => {
                tracing::warn!(connector = name, %err, "no DRM surface for the new display");
                return;
            }
        };
        let others = self.lit_test_heads(None);
        let combined = self.combined_tests;
        let device = &self.device;
        #[cfg(debug_assertions)]
        let faults = &self.faults;
        let Some(mode) = validate(&candidates, mode_name, |mode| {
            #[cfg(debug_assertions)]
            injected_fault(faults, &name, &mode)?;
            surface.use_mode(mode).map_err(|err| err.to_string())?;
            if combined {
                let mut all = others.clone();
                all.push(TestHead {
                    connector: p.handle,
                    crtc,
                    mode,
                });
                combined_test(device, &all)?;
            }
            Ok::<(), String>(())
        }) else {
            tracing::warn!(
                connector = name,
                "no mode of the new display passed; it stays dark"
            );
            return;
        };
        if let Err(err) = surface.use_vrr(false) {
            tracing::debug!(%err, "VRR could not be turned off (no VRR property?)");
        }
        let size_mm = p.info.size().unwrap_or((0, 0));
        tracing::info!(connector = name, mode = mode_name(&mode), "output added");
        state.monitor.set_saved(&name);
        let output = output::create_physical(
            state,
            &name,
            (size_mm.0 as i32, size_mm.1 as i32),
            mode.into(),
            u32::from(p.handle),
        );
        let formats = self.renderer.egl_context().dmabuf_render_formats().clone();
        let compositor = match new_compositor(&output, surface, &self.gbm, formats, &self.device) {
            Ok(compositor) => compositor,
            Err(err) => {
                tracing::warn!(connector = name, %err, "no compositor for the new display");
                output::remove(state, &output);
                return;
            }
        };
        let mut head = Head::new(p.handle, name, mode, compositor, output, size_mm);
        head.gamma.wanted = self.heads.first().and_then(|other| other.gamma.wanted);
        // Its kept software brightness (brightness.rs).
        head.gamma.dim = Some(state.ramp_brightness(&head.name)).filter(|&p| p < 100);
        let blanked = self.heads.iter().any(|other| other.pacer.is_blanked());
        if blanked {
            head.pacer.set_blanked(true);
        }
        if self.tracker.is_paused() {
            head.pacer.pause();
        }
        self.heads.push(head);
        let h = self.heads.len() - 1;
        self.settings_learn(h, &p.info, state);
        let dark = self.tracker.is_paused() || blanked;
        self.mark_dark(h, state, dark);
        state.request_redraw();
        self.render(h, state);
    }

    /// The lit heads (connected, shown) as a combined test sees them, but `except`.
    fn lit_test_heads(&self, except: Option<usize>) -> Vec<TestHead> {
        self.heads
            .iter()
            .enumerate()
            .filter(|(i, head)| Some(*i) != except && head.pacer.is_connected())
            .map(|(_, head)| TestHead {
                connector: head.connector,
                crtc: head.compositor.crtc(),
                mode: head.mode,
            })
            .collect()
    }

    /// Head `h`'s display came back after its cable went (or another display is on the
    /// connector): the next frame is a full modeset, at the same mode if the display
    /// still offers it, else at the one mode.rs chooses (the output and layout follow
    /// its size); then everything is redrawn.
    fn reconnect(&mut self, h: usize, info: &connector::Info, state: &mut Sash) {
        // Another display may be on the connector now.
        let name = self.heads[h].name.clone();
        state.set_panel_for(
            &name,
            info.interface().as_str(),
            info.size().unwrap_or((0, 0)),
        );
        self.heads[h].size_mm = info.size().unwrap_or((0, 0));
        self.heads[h].offered = offered_modes(info);
        let names: Vec<ModeName> = self.heads[h].offered.iter().map(|(n, _)| *n).collect();
        let recommended = choose_output_recommended(info);
        if let Some(mode) = self.heads[h].revert_pending.take()
            && info.modes().iter().any(|m| same_timings(m, &mode))
        {
            // A trial ended while the display was off.
            self.switch_mode(h, &[mode], state, "a trial ended while the display was off");
        }
        // Asked again: a revert above may have changed the mode in use.
        if !info
            .modes()
            .iter()
            .any(|m| same_timings(m, &self.heads[h].mode))
        {
            let order = mode::candidates(&connector_info(self.heads[h].connector, info));
            let candidates: Vec<Mode> = order.iter().map(|&i| info.modes()[i]).collect();
            if !self.switch_mode(
                h,
                &candidates,
                state,
                "the display no longer offers the mode in use",
            ) {
                state.set_monitor_for(&name, names, None, recommended);
                return;
            }
        }
        let head = &mut self.heads[h];
        state.set_monitor_for(&name, names, Some(mode_name_of(&head.mode)), recommended);
        tracing::info!(
            connector = head.name,
            mode = format!(
                "{}x{}@{}",
                head.mode.size().0,
                head.mode.size().1,
                head.mode.vrefresh()
            ),
            "display connected again: full modeset"
        );
        head.modeset_pending = true;
        head.gamma.reset();
        // Still dark while the session is switched away or the screen is off.
        let dark = self.tracker.is_paused() || self.heads[h].pacer.is_blanked();
        self.mark_dark(h, state, dark);
        if self.heads[h].pacer.set_connected(true) {
            self.render(h, state);
        }
    }

    /// Head `h`'s display is still connected but reports other modes or another size:
    /// Settings is told what it offers now. The mode in use stays (as before M3; a
    /// mode no longer offered is logged).
    fn display_changed(&mut self, h: usize, info: &connector::Info, state: &mut Sash) {
        let head = &mut self.heads[h];
        head.size_mm = info.size().unwrap_or((0, 0));
        if !info.modes().iter().any(|m| same_timings(m, &head.mode)) {
            tracing::info!(
                connector = head.name,
                "the display no longer lists the mode in use; it stays until a reconnect"
            );
        }
        self.settings_learn(h, info, state);
    }

    /// The CRTC's ramp size of head `h`, read once per modeset (0: none, or not
    /// readable).
    fn gamma_size(&mut self, h: usize) -> usize {
        if let Some(size) = self.heads[h].gamma.size {
            return size;
        }
        let size = match self.device.get_crtc(self.heads[h].compositor.crtc()) {
            Ok(info) => info.gamma_length() as usize,
            Err(err) => {
                tracing::debug!(%err, "CRTC not read for night light");
                0
            }
        };
        self.heads[h].gamma.size = Some(size);
        size
    }

    /// Head `h`'s ramp for the warmth wanted, if it is not on the CRTC yet and no page
    /// flip is pending (else at the next completed flip; called after every flip, so it
    /// does nothing at all when nothing changed). True if this output can be warmed.
    fn apply_gamma(&mut self, h: usize) -> bool {
        let head = &self.heads[h];
        let busy = head.queued.is_some()
            || self.tracker.is_paused()
            || !head.pacer.is_connected()
            || head.pacer.is_blanked()
            // The picture before ours is still up: our ramp comes with our first frame.
            || self.startup.is_holding();
        match gamma_step(&head.gamma, busy) {
            GammaStep::Nothing => return head.gamma.refused.is_none(),
            GammaStep::Wait => {
                return self.heads[h].gamma.refused.is_none() && self.gamma_size(h) >= 2;
            }
            GammaStep::Set => {}
        }
        let size = self.gamma_size(h);
        let wanted = self.heads[h].gamma.look();
        let (kelvin, dim) = wanted;
        let ramp = crate::night_light::ramp_dimmed(size, kelvin, dim.unwrap_or(100));
        let Some([red, green, blue]) = ramp else {
            // No ramp on this CRTC: nothing to set, ever (until a modeset).
            self.heads[h].gamma.refused = Some(wanted);
            return false;
        };
        let crtc = self.heads[h].compositor.crtc();
        match self.device.set_gamma(crtc, &red, &green, &blue) {
            Ok(()) => {
                let gamma = &mut self.heads[h].gamma;
                gamma.applied = Some(wanted);
                gamma.refused = None;
                tracing::info!(
                    connector = self.heads[h].name,
                    kelvin,
                    brightness = dim,
                    size,
                    "gamma ramp set"
                );
                true
            }
            // Master already gone (the session pausing): set again after the resume.
            Err(err) if master_gone(&err) => true,
            Err(err) => {
                tracing::warn!(%err, "the gamma ramp was refused: no night light");
                self.heads[h].gamma.refused = Some(wanted);
                false
            }
        }
    }

    /// Daylight on head `h`'s CRTC, if a warm ramp is on it (attempted at a session
    /// pause, when DRM master is often already gone, and at exit).
    fn restore_gamma(&mut self, h: usize) {
        if self.heads[h]
            .gamma
            .applied
            .is_some_and(|look| look != (None, None))
        {
            let size = self.gamma_size(h);
            if let Some([red, green, blue]) = crate::night_light::ramp(size, None) {
                let crtc = self.heads[h].compositor.crtc();
                match self.device.set_gamma(crtc, &red, &green, &blue) {
                    Ok(()) => tracing::info!("gamma ramp back to daylight"),
                    Err(err) if master_gone(&err) => {
                        tracing::debug!(%err, "gamma ramp not reset: DRM master already gone")
                    }
                    Err(err) => tracing::warn!(%err, "the gamma ramp was not reset"),
                }
            }
        }
        self.heads[h].gamma.applied = None;
    }

    /// sash-wm exits and a session takes the display next: daylight back (the session may
    /// be another compositor's), then the device is paused, so that dropping it commits
    /// nothing. Left alone, each CRTC would be turned off and the state from before
    /// sash-wm (the text console) set again, for the session to undo a moment later. The
    /// kernel still turns off what shows this process's buffers once it is gone. After the
    /// login, with the desktop's session in front, nothing is left to do. False if
    /// the display was not ours to leave (the session is paused otherwise).
    fn leave_display(&mut self) -> bool {
        if self.tracker.is_paused() {
            return self.tracker.is_left();
        }
        for h in 0..self.heads.len() {
            self.restore_gamma(h);
        }
        self.device.pause();
        tracing::info!("the display is left for the session");
        true
    }

    /// Head `h`'s mode is gone or another was chosen: the first candidate that passes
    /// its test commit (with several heads also the combined one) is used from the next
    /// frame on; the compositor, the output clients see, the monitor's layout area (the
    /// normal output-resize path) and the pacing follow. Returns false if none passes.
    fn switch_mode(&mut self, h: usize, candidates: &[Mode], state: &mut Sash, why: &str) -> bool {
        tracing::info!(
            connector = self.heads[h].name,
            candidates = ?candidates.iter().map(mode_name).collect::<Vec<_>>(),
            why,
            "mode candidates"
        );
        let others = self.lit_test_heads(Some(h));
        let combined = self.combined_tests && !others.is_empty();
        let (connector, crtc) = (self.heads[h].connector, self.heads[h].compositor.crtc());
        let device = &self.device;
        #[cfg(debug_assertions)]
        let (faults, name) = (&self.faults, self.heads[h].name.clone());
        let compositor = &mut self.heads[h].compositor;
        let Some(mode) = validate(candidates, mode_name, |mode| {
            #[cfg(debug_assertions)]
            injected_fault(faults, &name, &mode)?;
            compositor.use_mode(mode).map_err(|err| err.to_string())?;
            if combined {
                let mut all = others.clone();
                all.push(TestHead {
                    connector,
                    crtc,
                    mode,
                });
                combined_test(device, &all)?;
            }
            Ok::<(), String>(())
        }) else {
            tracing::warn!("no mode passed its test commit; the display stays dark");
            return false;
        };
        let head = &mut self.heads[h];
        tracing::info!(connector = head.name, from = ?head.mode, to = ?mode, why, "switching mode");
        head.mode = mode;
        head.refresh = refresh_period(&mode);
        head.pacer.set_refresh(head.refresh);
        output::set_mode(&head.output, mode.into());
        // A modeset: the ramp is read and set again after the next flip.
        head.gamma.reset();
        let size = output::logical_size(&head.output);
        if let Some(m) = self.monitor_of(h, state) {
            state.set_monitor_area(m, size);
        }
        true
    }

    /// A mode chosen in Settings for the display on `name` (display_mode.rs). Returns
    /// the mode in use afterwards, or None if nothing changed.
    fn change_mode(&mut self, name: &str, change: Change, state: &mut Sash) -> Option<ModeName> {
        let h = self.heads.iter().position(|head| head.name == name)?;
        let (wanted_name, revert) = match change {
            Change::Try(n) => (n, false),
            Change::Revert(n) => (n, true),
        };
        let wanted = self.heads[h]
            .offered
            .iter()
            .find(|(n, _)| *n == wanted_name)
            .map(|(_, m)| *m);
        if self.tracker.is_paused() || !self.heads[h].pacer.is_connected() {
            // No test commit is possible now; a revert waits for the way back.
            if revert && let Some(mode) = wanted {
                self.heads[h].revert_pending = Some(mode);
                return Some(wanted_name);
            }
            return None;
        }
        let mut candidates: Vec<Mode> = wanted.into_iter().collect();
        if revert {
            // If the old mode no longer passes: the M9 rule.
            let connector = self.heads[h].connector;
            if let Ok(info) = self.device.get_connector(connector, false) {
                let order = mode::candidates(&connector_info(connector, &info));
                candidates.extend(order.iter().map(|&i| info.modes()[i]));
            }
        }
        if candidates.is_empty() {
            return None;
        }
        let why = if revert {
            "going back from a trial"
        } else {
            "a mode chosen in Settings"
        };
        if !self.switch_mode(h, &candidates, state, why) {
            return None;
        }
        state.request_redraw();
        Some(mode_name_of(&self.heads[h].mode))
    }

    /// The screens off for idleness (true) or on again (false), every head. Off:
    /// rendering stops as for a pulled cable and the CRTCs are turned off (after a
    /// pending flip). On: the next frames are full modesets, as after a reconnect, and
    /// everything is redrawn. Returns whether the screens are off now.
    fn set_screen_off(&mut self, off: bool, state: &mut Sash) -> bool {
        if state.login_is_over() {
            return false;
        }
        let mut all_off = true;
        for h in 0..self.heads.len() {
            all_off &= self.set_head_off(h, off, state);
        }
        off && all_off
    }

    fn set_head_off(&mut self, h: usize, off: bool, state: &mut Sash) -> bool {
        if off == self.heads[h].pacer.is_blanked() {
            return off;
        }
        if off {
            let shown = self.heads[h].pacer.is_active();
            if shown && self.heads[h].queued.is_none() && !self.turn_crtc_off(h) {
                // Still showing the session: nothing changes.
                return false;
            }
            tracing::info!(
                connector = self.heads[h].name,
                "screen off: the CRTC is turned off, windows are kept"
            );
            let head = &mut self.heads[h];
            head.pacer.set_blanked(true);
            head.watchdog.reset();
            // A frame waits for its flip: the CRTC goes off when it completes.
            head.blank_after_flip = shown && head.queued.is_some();
            // Nothing is shown: a lock asked for now is confirmed at once.
            self.mark_dark(h, state, true);
            true
        } else {
            tracing::info!(connector = self.heads[h].name, "screen on: full modeset");
            let head = &mut self.heads[h];
            head.blank_after_flip = false;
            head.modeset_pending = true;
            head.gamma.reset();
            let dark = self.tracker.is_paused() || !self.heads[h].pacer.is_connected();
            self.mark_dark(h, state, dark);
            if self.heads[h].pacer.set_blanked(false) {
                self.render(h, state);
            }
            false
        }
    }

    /// Turns head `h`'s CRTC, its planes and its connector off (the display goes to
    /// standby). False if the driver refused (the screen stays on).
    fn turn_crtc_off(&mut self, h: usize) -> bool {
        match self.heads[h].compositor.surface().clear() {
            Ok(()) => true,
            Err(err) => {
                tracing::warn!(%err, "turning the CRTC off failed: the screen stays on");
                false
            }
        }
    }

    /// Clears head `h`'s CRTC, so that its next frame commits a full modeset (a plain
    /// page flip would leave a reconnected display dark, e.g. with a bad link status).
    fn force_modeset(&mut self, h: usize) {
        // Nothing of ours is on the display yet: what was found there is unknown to
        // Smithay, and only the full reset turns it off.
        if self.first.use_up() {
            self.reset_display();
            return;
        }
        let compositor = &mut self.heads[h].compositor;
        if let Err(err) = compositor.surface().clear() {
            tracing::warn!(%err, "clearing the CRTC before the modeset failed");
        }
        if let Err(err) = compositor.reset_state() {
            tracing::warn!(%err, "DRM state reset failed");
        }
        compositor.reset_buffers();
    }

    fn run(&mut self, step: Step, state: &mut Sash) {
        match step {
            Step::StopRendering => {
                self.startup.stop_holding();
                self.first.paused();
                for head in &mut self.heads {
                    head.pacer.pause();
                    head.watchdog.reset();
                }
                // The user's input goes to another VT: the idle clock waits.
                state.idle_session_active(false);
                // Nothing is shown while switched away: a lock asked for now is
                // confirmed at once, and the first frame after the resume is locked.
                state.set_output_dark(true);
            }
            Step::SuspendInput => {
                if let Some(libinput) = &self.libinput {
                    libinput.suspend();
                }
            }
            Step::PauseDrm => {
                // The console (or another session) gets daylight back.
                for h in 0..self.heads.len() {
                    self.restore_gamma(h);
                }
                self.device.pause();
            }
            Step::LeaveDrm => self.device.pause(),
            Step::ActivateDrm => {
                if let Err(err) = self.device.activate(true) {
                    tracing::error!(%err, "could not take the DRM device back");
                }
            }
            Step::ResetDrmState => {
                // Taking the device back turned every output off.
                self.first.flipped();
                for head in &mut self.heads {
                    if let Err(err) = head.compositor.reset_state() {
                        tracing::warn!(%err, "DRM state reset failed");
                    }
                    // Read and set again after the next flip.
                    head.gamma.reset();
                }
            }
            Step::ResumeInput => {
                // Not opened yet: once everything is drawn again (RedrawAll).
                if self.libinput.as_mut().is_some_and(|l| l.resume().is_err()) {
                    tracing::error!("libinput could not resume");
                }
            }
            Step::RedrawAll => {
                for h in 0..self.heads.len() {
                    self.redraw_after_resume(h, state);
                }
                // Back from another VT: the user is here (input for the idle clock).
                state.idle_session_active(true);
                for h in 0..self.heads.len() {
                    // Still dark if the display is gone.
                    let dark = !self.heads[h].pacer.is_connected();
                    self.mark_dark(h, state, dark);
                    if self.heads[h].pacer.resume() {
                        self.render(h, state);
                    }
                }
                self.want_input(state);
            }
        }
    }

    /// The session is back: head `h`'s pending revert, its buffers, the screen on again
    /// (the reset state means a full modeset).
    fn redraw_after_resume(&mut self, h: usize, state: &mut Sash) {
        if let Some(mode) = self.heads[h].revert_pending.take() {
            // A trial ended while the session was paused: that mode, else the M9 rule's
            // candidates; Settings is told what is in use.
            let mut candidates = vec![mode];
            let connector = self.heads[h].connector;
            if let Ok(info) = self.device.get_connector(connector, false) {
                let order = mode::candidates(&connector_info(connector, &info));
                candidates.extend(order.iter().map(|&i| info.modes()[i]));
            }
            self.switch_mode(
                h,
                &candidates,
                state,
                "a trial ended while the session was paused",
            );
            let name = self.heads[h].name.clone();
            let known = state.monitor.output(&name).cloned().unwrap_or_default();
            state.set_monitor_for(
                &name,
                known.modes,
                Some(mode_name_of(&self.heads[h].mode)),
                known.recommended,
            );
        }
        self.heads[h].compositor.reset_buffers();
        if self.heads[h].pacer.is_blanked() {
            tracing::info!(
                connector = self.heads[h].name,
                "session resumed: the screen turns on"
            );
            self.heads[h].pacer.set_blanked(false);
            self.heads[h].blank_after_flip = false;
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_gpu_with_a_display_wins_over_an_empty_primary() {
        use std::path::{Path, PathBuf};
        let root = std::env::temp_dir().join(format!("sash-gpu-pick-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir(&root).unwrap();
        struct Gone(PathBuf);
        impl Drop for Gone {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let drm = Gone(root);
        for (name, status) in [
            ("card0-HDMI-A-1", "connected"),
            ("card1-HDMI-A-2", "disconnected"),
            ("card1-Writeback-1", "unknown"),
        ] {
            std::fs::create_dir(drm.0.join(name)).unwrap();
            std::fs::write(drm.0.join(name).join("status"), format!("{status}\n")).unwrap();
        }
        let (card0, card1) = (
            PathBuf::from("/dev/dri/card0"),
            PathBuf::from("/dev/dri/card1"),
        );
        let connected = |gpu: &Path| super::has_connected_display(&drm.0, gpu);
        assert!(connected(&card0));
        assert!(!connected(&card1));
        let all = [card0.clone(), card1.clone()];
        // The iGPU the firmware booted on has nothing plugged in: the card does.
        assert_eq!(
            super::pick_gpu(Some(card1.clone()), &all, connected),
            Some(card0.clone())
        );
        // A primary with a display keeps it.
        assert_eq!(
            super::pick_gpu(Some(card0.clone()), &all, connected),
            Some(card0.clone())
        );
        // Nothing connected anywhere: the primary as before (it then says why).
        assert_eq!(
            super::pick_gpu(Some(card1.clone()), &all, |_| false),
            Some(card1.clone())
        );
        assert_eq!(super::pick_gpu(None, &all, |_| false), Some(card0));
        assert_eq!(super::pick_gpu(None, &[], |_| false), None);
    }

    use super::{Gamma, GammaStep, gamma_step, master_gone, validate};

    /// Night light's ramp: set once per change, between flips; nothing after it is on
    /// the CRTC (every flip asks); a refused value is not tried again until the value
    /// changes or a reset (resume, modeset); a reset sets it again.
    #[test]
    fn the_ramp_is_set_once_per_change_and_never_retried_after_a_refusal() {
        let mut g = Gamma::default();
        assert_eq!(gamma_step(&g, false), GammaStep::Set, "daylight at startup");
        assert_eq!(
            gamma_step(&g, true),
            GammaStep::Wait,
            "not while a flip is pending"
        );
        g.applied = Some((None, None));
        assert_eq!(
            gamma_step(&g, false),
            GammaStep::Nothing,
            "every later flip"
        );
        g.wanted = Some(4000);
        assert_eq!(gamma_step(&g, true), GammaStep::Wait);
        assert_eq!(gamma_step(&g, false), GammaStep::Set);
        g.refused = Some((Some(4000), None));
        assert_eq!(
            gamma_step(&g, false),
            GammaStep::Nothing,
            "refused: not again"
        );
        g.wanted = Some(3400);
        assert_eq!(
            gamma_step(&g, false),
            GammaStep::Set,
            "a new value is tried"
        );
        g.applied = Some((Some(3400), None));
        g.refused = None;
        assert_eq!(gamma_step(&g, false), GammaStep::Nothing);
        // A software brightness (brightness.rs) is part of the ramp: a change sets it.
        g.dim = Some(40);
        assert_eq!(gamma_step(&g, false), GammaStep::Set, "dimmed");
        g.applied = Some((Some(3400), Some(40)));
        assert_eq!(gamma_step(&g, false), GammaStep::Nothing);
        g.size = Some(1024);
        g.reset();
        assert_eq!((g.applied, g.size, g.refused), (None, None, None));
        assert_eq!(
            gamma_step(&g, false),
            GammaStep::Set,
            "after a resume or modeset"
        );
    }

    /// The race at a session pause (stage C run 4): "Permission denied (os error 13)"
    /// is the expected refusal; other errors are not.
    #[test]
    fn a_flip_refused_with_eacces_is_the_pause_race() {
        use std::io::Error;
        assert!(master_gone(&Error::from_raw_os_error(13)));
        assert!(
            !master_gone(&Error::from_raw_os_error(16)),
            "EBUSY is a real error"
        );
        assert!(
            !master_gone(&Error::from_raw_os_error(22)),
            "EINVAL is a real error"
        );
        assert!(!master_gone(&Error::other("not an OS error")));
    }

    #[test]
    fn validation_takes_the_first_candidate_that_passes_in_order() {
        let name = |m: &u32| m.to_string();
        let mut tried = Vec::new();
        // The driver refuses 240 and 120 (e.g. link bandwidth); 60 passes.
        let passed = validate(&[240, 120, 60, 30], name, |m| {
            tried.push(m);
            if m > 60 {
                Err("test commit failed")
            } else {
                Ok(())
            }
        });
        assert_eq!(passed, Some(60));
        assert_eq!(tried, vec![240, 120, 60], "stops at the first that passes");
        // Nothing passes: None (the caller exits and leaves the display untouched).
        assert_eq!(
            validate(&[240, 120], name, |_| Err("test commit failed")),
            None
        );
        assert_eq!(validate(&[], name, |_: u32| Ok::<(), &str>(())), None);
    }
}
