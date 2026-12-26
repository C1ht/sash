// SPDX-License-Identifier: Apache-2.0

use std::{ffi::OsString, time::Instant};

use smithay::{
    desktop::{Space, Window, utils::send_frames_surface_tree},
    input::{Seat, SeatState, keyboard::XkbConfig},
    output::Output,
    reexports::{
        calloop::{LoopHandle, LoopSignal, ping::Ping},
        wayland_server::DisplayHandle,
    },
    wayland::{
        compositor::CompositorState, cursor_shape::CursorShapeManagerState,
        presentation::PresentationState, shell::xdg::XdgShellState,
        shell::xdg::decoration::XdgDecorationState, shm::ShmState,
    },
};

use crate::{
    cursor::Cursor,
    dmabuf::Dmabufs,
    keybinds::{Keybinds, Modifier},
    popups::Popups,
    render::Overlay,
    server::Server,
    windows::Windows,
};

const KEY_REPEAT_DELAY_MS: i32 = 600;
const KEY_REPEAT_RATE: i32 = 25;
/// How long a monitor may go without presenting before the windows on it take their
/// frame callbacks from another output they reach onto (plan, section 3.6).
const OWN_OUTPUT_STALE: std::time::Duration = std::time::Duration::from_secs(1);

/// Smithay's bookkeeping for each global sash-wm advertises.
pub struct Protocols {
    pub compositor: CompositorState,
    pub shm: ShmState,
    pub xdg_shell: XdgShellState,
    pub seat: SeatState<Sash>,
    #[expect(
        dead_code,
        reason = "the global lives on the display; this keeps its id"
    )]
    pub cursor_shape: CursorShapeManagerState,
    #[expect(
        dead_code,
        reason = "the global lives on the display; this keeps its id"
    )]
    pub xdg_decoration: XdgDecorationState,
    /// wlr-layer-shell, privileged (layer_shell.rs).
    pub layer_shell: smithay::wayland::shell::wlr_layer::WlrLayerShellState,
}

impl Protocols {
    /// Creates the globals. The output global is created by the backend with the output.
    fn advertise(display: &DisplayHandle) -> Self {
        Self {
            compositor: CompositorState::new::<Sash>(display),
            // ARGB8888 and XRGB8888 are always advertised; ABGR8888 is tiny-skia's byte
            // order, so sash-ui's CPU drawing needs no swap (owner, after M16). Smithay's
            // GLES renderer imports it (GLES 2 and 3).
            shm: ShmState::new::<Sash>(
                display,
                vec![smithay::reexports::wayland_server::protocol::wl_shm::Format::Abgr8888],
            ),
            xdg_shell: XdgShellState::new::<Sash>(display),
            seat: SeatState::new(),
            cursor_shape: CursorShapeManagerState::new::<Sash>(display),
            xdg_decoration: XdgDecorationState::new::<Sash>(display),
            layer_shell: smithay::wayland::shell::wlr_layer::WlrLayerShellState::new_with_filter::<
                Sash,
                _,
            >(display, crate::trust::layer_shell_allowed),
        }
    }
}

/// The compositor state every protocol handler works on.
pub struct Sash {
    pub display_handle: DisplayHandle,
    pub protocols: Protocols,
    /// The only seat, with one keyboard and one pointer.
    pub seat: Seat<Sash>,

    /// Mapped windows at their tile positions, and the output. Used for output
    /// enter/leave and frame callbacks; drawing and hit-testing go through `windows`.
    pub space: Space<Window>,
    /// Surfaces told the output's scale (surface_hints.rs).
    pub scaled: crate::surface_hints::Scaled,
    pub windows: Windows,
    pub popups: Popups,
    /// Layer-shell surfaces (layer_shell.rs).
    pub layers: crate::layer_shell::Layers,
    /// Clipboard and drag and drop (M10).
    pub clipboard: crate::data_device::DataDevices,
    /// Xwayland and the X11 window manager (xwayland.rs).
    pub xwayland: crate::xwayland::Xwayland,
    pub dmabufs: Dmabufs,
    /// Explicit sync (syncobj.rs): set by the DRM backend when the device can wait on
    /// syncobj points; None nested and on devices without it.
    pub syncobj: Option<smithay::wayland::drm_syncobj::DrmSyncobjState>,
    /// Commits waiting for their buffer (syncobj.rs): sources registered and not ended.
    pub buffer_waits: usize,
    pub cursor: Cursor,
    /// Set when sash-wm must exit with an error (renderer recovery gave up).
    pub fatal: Option<String>,
    /// Leaves the display as it is for the session that starts next (set by the DRM
    /// backend; called by main.rs after the login screen is done, never otherwise). True
    /// if it was given up.
    pub leave_display: Option<Box<dyn FnOnce() -> bool>>,
    /// The handover from the login screen (handover.rs): told by the DRM backend.
    pub handover: Option<crate::handover::Handover>,
    /// The cursor theme (Adwaita, size 24; shapes loaded on first use).
    pub cursor_theme: crate::cursor_theme::CursorTheme,
    /// Snap preview and fullscreen backdrop.
    pub overlay: Overlay,
    /// Server-side decorations: the pointer on them and their buffers.
    pub decorations: crate::decorations::Decorations,
    /// KDE's server-decoration protocol, for GTK (kde_decoration.rs).
    pub kde_decorations: crate::kde_decoration::KdeDecorations,
    /// Window titles for the bars (titles.rs).
    pub titles: crate::titles::Titles,
    /// The appearance setting (owner, M18b); until the settings protocol exists, a value
    /// here. Every colour comes from its theme.
    pub appearance: sash_theme::Appearance,
    /// The inactive dim, one of the effect toggles (owner, M18b: default on).
    pub dim: bool,
    /// Window motion (owner, 2026-12-10): what is drawn follows the layout; its
    /// enabled flag is the animations effect toggle.
    pub motion: crate::motion::Motion,
    /// What each window looked like last frame, and the windows closing (ghosts.rs).
    /// Rendering takes `&Sash`, hence the cell.
    pub ghosts: std::cell::RefCell<crate::ghosts::Ghosts>,
    /// The login screen's picture over the first desktop (arrival.rs).
    pub arrival: crate::arrival::Cell,
    /// The login screen's last fade, in greeter mode (farewell.rs).
    pub farewell: crate::farewell::Cell,
    /// The background blur kept between frames (blur.rs).
    pub blur: std::cell::RefCell<crate::blur::Cache>,
    /// The outer edge and shadows under the shell's glass (glass_shadow.rs).
    pub glass_shadows: std::cell::RefCell<crate::glass_shadow::Cache>,
    /// The accent setting (teal by default; blue is the preset).
    pub accent: sash_theme::Accent,
    /// The settings and sash_settings_v1 (settings.rs).
    pub settings: crate::settings::SettingsState,
    /// The windows mod+D put away (show_desktop.rs).
    pub put_away: Vec<crate::show_desktop::PutAway>,
    /// Applies the pointer settings to the input devices (the DRM backend sets it).
    pub input_settings: Option<crate::settings::ApplyInput>,
    /// The monitor's modes and a mode on trial (display_mode.rs).
    pub monitor: crate::display_mode::Monitor,
    /// Night light: the backend's ramp, the warmth wanted, the clock timer.
    pub night_light: crate::night_light::NightLight,
    /// Displays' brightness (brightness.rs).
    pub brightness: crate::brightness::Brightness,
    /// The session lock (session_lock.rs).
    pub session_lock: crate::session_lock::SessionLock,
    /// The idle clock, the screen's power and idle-inhibit (idle.rs).
    pub idle: crate::idle::Idle,
    /// Privileged connections (trust.rs).
    pub trust: crate::trust::Trust,
    /// The shell's window list and sash_shell_v1 (window_list.rs).
    pub window_list: crate::window_list::WindowList,
    /// The shell's per-monitor objects (sash_shell_output_v1; shell_output.rs).
    pub shell_outputs: crate::shell_output::ShellOutputs,
    /// The Text Editor's bindings and the files waiting for it (text_editor.rs).
    pub text_editor: crate::text_editor::Relay,
    /// Gallery's bindings and the pictures waiting for it (gallery.rs).
    pub gallery: crate::gallery::Relay,
    /// Files' bindings and the folders waiting for it (files.rs).
    pub files: crate::files::Relay,
    /// Software's bindings and the places waiting for it (software.rs).
    pub software: crate::software::Relay,
    /// The file dialogs started for the shell and their X11 parents (file_chooser.rs).
    pub file_chooser: crate::file_chooser::Choosers,
    /// The System monitor's bindings and who does not answer pings (system_monitor.rs).
    pub system_monitor: crate::system_monitor::Monitor,
    pub switcher: crate::switcher::Switcher,
    /// The emoji picker (emoji.rs) and what apps say of their text fields
    /// (text_input.rs).
    pub emoji: crate::emoji::EmojiPicker,
    pub text_inputs: crate::text_input::TextInputs,
    /// The dock menu's window previews (menu_previews.rs).
    pub menu_previews: crate::menu_previews::MenuPreviews,
    /// Screenshots waiting for a frame (screenshot.rs).
    pub screenshots: crate::screenshot::Screenshots,
    /// Screen capture for the shell (image_capture.rs).
    pub image_capture: crate::image_capture::ImageCapture,
    /// The workspace switcher (Super+Tab; workspace_switcher.rs).
    pub workspace_switcher: crate::workspace_switcher::WorkspaceSwitcher,
    /// sash-shell's process (shell_process.rs).
    pub shell_process: crate::shell_process::ShellProcess,
    /// The screen reader and the keys it asked for (screen_reader.rs).
    pub screen_reader: crate::screen_reader::ScreenReader,
    /// `sash-wm --greeter` (greeter.rs): the login screen's process; None otherwise.
    pub greeter: Option<crate::greeter::Greeter>,
    /// xdg-activation tokens (activation.rs).
    pub activation: smithay::wayland::xdg_activation::XdgActivationState,
    /// Pointer lock and confinement (pointer_lock.rs).
    pub pointer_lock: crate::pointer_lock::PointerLock,
    /// xdg-foreign's exported windows and the modal-dialog focus rule (xdg_hints.rs).
    pub xdg_hints: crate::xdg_hints::XdgHints,
    pub keybinds: Keybinds,

    /// Process start; the clock for frame callback timestamps and startup time.
    pub started: Instant,
    pub loop_signal: LoopSignal,
    /// The shell ended the session (the tests' loop does not stop).
    #[cfg(test)]
    pub session_ended: bool,
    /// Switches to another VT through the session (DRM backend); None when nested.
    pub vt_switch: Option<Box<dyn FnMut(i32)>>,
    /// wp_presentation, advertised by the DRM backend (real on-screen times).
    pub presentation: Option<PresentationState>,
    pub loop_handle: LoopHandle<'static, Server>,
    redraw: Ping,
    /// The monitors (by index, a bit each) that need a new frame (M1.1): a change on
    /// one monitor redraws only that one, so an untouched output stays at 0 frames.
    /// Backends with one output draw on any request.
    redraw_outputs: std::cell::Cell<u32>,
    /// The backend draws the named arrow itself (DRM); nested, the host draws it.
    pub draws_named_cursor: bool,
    /// Frames requested because the cursor sash-wm draws moved.
    pub cursor_frames: crate::cursor::CursorFrames,
    /// The pointer has moved since startup; until then rule A ignores it.
    pub pointer_has_moved: bool,
    /// Focus follows the cursor, the activated state, the pointer refresh (focus.rs).
    pub focus: crate::focus::Focus,
    /// Tests: the display of each terminal the keybind asked for (no foot is started).
    #[cfg(test)]
    pub terminals_spawned: std::cell::RefCell<Vec<std::ffi::OsString>>,
    /// Debug recording (feature `debug-record`), when SASH_DEBUG_RECORD is set.
    #[cfg(feature = "debug-record")]
    pub recorder: Option<crate::record::Recorder>,
}

impl Sash {
    /// The theme of the current appearance.
    pub fn theme(&self) -> &'static sash_theme::Theme {
        sash_theme::Theme::with_accent(self.appearance.mode(), self.accent)
    }

    pub fn new(
        display_handle: DisplayHandle,
        loop_signal: LoopSignal,
        loop_handle: LoopHandle<'static, Server>,
        redraw: Ping,
        started: Instant,
        modifier: Modifier,
        socket_name: OsString,
    ) -> Self {
        let mut protocols = Protocols::advertise(&display_handle);
        let window_list = crate::window_list::WindowList::new(&display_handle);
        crate::settings::SettingsState::advertise(&display_handle);
        crate::blur::advertise(&display_handle);
        crate::window_bar::advertise(&display_handle);
        crate::text_editor::advertise(&display_handle);
        crate::gallery::advertise(&display_handle);
        crate::files::advertise(&display_handle);
        crate::software::advertise(&display_handle);
        crate::system_monitor::advertise(&display_handle);
        crate::session_lock::advertise(&display_handle);
        crate::image_capture::advertise(&display_handle);
        let activation =
            smithay::wayland::xdg_activation::XdgActivationState::new::<Sash>(&display_handle);
        let clipboard = crate::data_device::DataDevices::new(&display_handle);
        crate::pointer_lock::advertise(&display_handle);
        crate::surface_hints::advertise(&display_handle);
        let text_inputs = crate::text_input::advertise(&display_handle);
        let xdg_hints = crate::xdg_hints::advertise(&display_handle);
        let xwayland = crate::xwayland::Xwayland::new(&display_handle);
        let mut idle = crate::idle::Idle::default();
        idle.advertise(&display_handle);
        let kde_decorations = crate::kde_decoration::KdeDecorations::advertise(&display_handle);
        let mut seat = protocols.seat.new_wl_seat(&display_handle, "seat0");
        if let Err(err) =
            seat.add_keyboard(XkbConfig::default(), KEY_REPEAT_DELAY_MS, KEY_REPEAT_RATE)
        {
            tracing::error!(%err, "no keyboard: the default xkb keymap failed to load");
        }
        seat.add_pointer();

        Self {
            display_handle,
            protocols,
            seat,
            space: Space::default(),
            scaled: Default::default(),
            windows: Windows::new(),
            popups: Popups::default(),
            layers: Default::default(),
            clipboard,
            xwayland,
            dmabufs: Dmabufs::default(),
            syncobj: None,
            buffer_waits: 0,
            cursor: Cursor::default(),
            cursor_theme: crate::cursor_theme::CursorTheme::system(),
            fatal: None,
            leave_display: None,
            handover: None,
            overlay: Overlay::new(),
            decorations: crate::decorations::Decorations::new(),
            kde_decorations,
            titles: Default::default(),
            appearance: sash_theme::Appearance::default(),
            dim: true,
            motion: Default::default(),
            ghosts: Default::default(),
            arrival: Default::default(),
            farewell: Default::default(),
            blur: Default::default(),
            glass_shadows: Default::default(),
            accent: sash_theme::Accent::default(),
            settings: Default::default(),
            put_away: Vec::new(),
            input_settings: None,
            monitor: crate::display_mode::Monitor::default(),
            night_light: crate::night_light::NightLight::default(),
            brightness: crate::brightness::Brightness::default(),
            session_lock: Default::default(),
            idle,
            trust: crate::trust::Trust::new(&loop_handle),
            window_list,
            shell_outputs: Default::default(),
            text_editor: crate::text_editor::Relay::default(),
            gallery: crate::gallery::Relay::default(),
            files: crate::files::Relay::default(),
            software: crate::software::Relay::default(),
            file_chooser: crate::file_chooser::Choosers::default(),
            system_monitor: Default::default(),
            switcher: Default::default(),
            emoji: Default::default(),
            text_inputs,
            menu_previews: Default::default(),
            screenshots: Default::default(),
            image_capture: Default::default(),
            workspace_switcher: Default::default(),
            activation,
            pointer_lock: Default::default(),
            xdg_hints,
            shell_process: Default::default(),
            screen_reader: Default::default(),
            greeter: None,
            keybinds: Keybinds::new(modifier, socket_name),
            started,
            loop_signal,
            #[cfg(test)]
            session_ended: false,
            vt_switch: None,
            presentation: None,
            loop_handle,
            redraw,
            redraw_outputs: std::cell::Cell::new(0),
            draws_named_cursor: false,
            cursor_frames: Default::default(),
            pointer_has_moved: false,
            focus: crate::focus::Focus::new(),
            #[cfg(test)]
            terminals_spawned: Default::default(),
            #[cfg(feature = "debug-record")]
            recorder: None,
        }
    }

    /// Advertises wp_presentation with the monotonic clock (DRM backend).
    pub fn enable_presentation(&mut self) {
        // CLOCK_MONOTONIC is clock id 1.
        self.presentation = Some(PresentationState::new::<Sash>(&self.display_handle, 1));
    }

    /// Asks the backend for a new frame. Requests made before the frame is drawn
    /// are merged into one.
    pub fn request_redraw(&self) {
        #[cfg(feature = "debug-record")]
        if let Some(recorder) = &self.recorder {
            crate::record::Counters::bump(&recorder.counters.redraws_requested);
        }
        self.redraw_outputs.set(u32::MAX);
        self.redraw.ping();
    }

    /// Asks for a new frame on monitor `m` only (M1.1).
    pub fn request_redraw_on(&self, m: usize) {
        #[cfg(feature = "debug-record")]
        if let Some(recorder) = &self.recorder {
            crate::record::Counters::bump(&recorder.counters.redraws_requested);
        }
        self.redraw_outputs
            .set(self.redraw_outputs.get() | 1u32.checked_shl(m as u32).unwrap_or(0));
        self.redraw.ping();
    }

    /// Asks for a new frame on the monitors a window is drawn on: its own, and any
    /// output its rectangle reaches (M1.1).
    pub fn request_redraw_for_window(&self, id: crate::layout::WindowId) {
        let Some(own) = self.windows.monitor_of(id) else {
            self.request_redraw();
            return;
        };
        self.request_redraw_on(own);
        let monitor = self.windows.monitor(own);
        if let Some(rect) = monitor.layout.shown_rect(id).map(|r| monitor.to_global(r)) {
            for (i, other) in self.windows.monitors().iter().enumerate() {
                if i != own && rect.overlaps(&other.global()) {
                    self.request_redraw_on(i);
                }
            }
        }
    }

    /// Whether monitor `m` was asked for a frame (not cleared).
    #[cfg(test)]
    pub fn redraw_wanted_on(&self, m: usize) -> bool {
        self.redraw_outputs.get() & 1u32.checked_shl(m as u32).unwrap_or(0) != 0
    }

    /// Whether monitor `m` was asked for a frame since the last call; clears it
    /// (backends with several outputs: DRM with several heads, the harness).
    pub fn take_redraw_on(&self, m: usize) -> bool {
        let bit = 1u32.checked_shl(m as u32).unwrap_or(0);
        let had = self.redraw_outputs.get() & bit != 0;
        self.redraw_outputs.set(self.redraw_outputs.get() & !bit);
        had
    }

    /// Called by the backend when it starts drawing a frame. Window motion moves on;
    /// while something moves, the next frame is requested.
    pub fn frame_started(&mut self) {
        self.cursor_frames.frame_started();
        if self.update_motion() {
            self.request_redraw();
        }
    }

    /// Feeds this frame's window rectangles to the motion (motion.rs). A pointer drag
    /// makes every change jump (owner: pointer-driven changes are never animated).
    fn update_motion(&mut self) -> bool {
        // Every monitor's windows, in global coordinates (monitors.rs), so a window
        // moving to another monitor keeps one track.
        let focused = self.windows.focused();
        let mut seen: Vec<crate::motion::Seen> = Vec::new();
        for m in 0..self.windows.monitors().len() {
            let monitor = self.windows.monitor(m);
            let fullscreen = monitor.layout.fullscreen();
            seen.extend(
                self.own_visible_windows(m)
                    .iter()
                    .map(|v| crate::motion::Seen {
                        id: v.id,
                        outer: monitor.to_global(v.outer),
                        fullscreen: fullscreen == Some(v.id),
                        focused: focused == Some(v.id),
                    }),
            );
        }
        // The bounding box of every output: a change of any jumps.
        let rects = self.windows.monitor_rects();
        let output = if rects.len() == 1 {
            self.windows.monitor(0).layout.output()
        } else {
            let x0 = rects.iter().map(|r| r.x).min().unwrap_or(0);
            let y0 = rects.iter().map(|r| r.y).min().unwrap_or(0);
            let x1 = rects.iter().map(|r| r.right()).max().unwrap_or(0);
            let y1 = rects.iter().map(|r| r.bottom()).max().unwrap_or(0);
            crate::layout::Rect::new(x0, y0, x1 - x0, y1 - y0)
        };
        let dragging = self.windows.drag.is_some();
        let moving = self.motion.update(&seen, output, dragging);
        let (target, cut) = self.overlay.preview_target();
        let preview = self.motion.update_preview(target, cut);
        let now = self.motion.frame_time();
        let ghosts = self.ghosts.get_mut();
        ghosts.retire(now);
        // A focus cross-fade starts from the title as it was last drawn.
        for id in self.motion.focus_started() {
            ghosts.start_title_fade(*id);
        }
        let motion = &self.motion;
        ghosts.keep_title_fades(|id| motion.focus_progress(id).is_some());
        moving || preview || ghosts.active(now) || self.arrival.get_mut().is_shown()
    }

    /// Called by the backend after a frame for `output` reached the screen.
    ///
    /// This is the only place clients get frame callbacks, so while an output is not
    /// presenting (for example a hidden nested window) the windows on it get none. With
    /// several monitors (M1.1, plan section 3.6) a window gets them from its own
    /// monitor's frames only, so it draws at its own monitor's rate; while its own
    /// monitor has not presented for a while (dark, hidden) it gets them from an output
    /// it reaches onto, else none.
    pub fn frame_presented(&mut self, output: &Output) {
        let time = self.started.elapsed();
        let here = self.windows.monitor_of_output(output);
        if let Some(m) = here {
            self.windows.monitor_mut(m).presented_at = Some(time);
        }
        let single = self.windows.monitors().len() <= 1;
        // While the session lock is active only the lock surface (and the locker's
        // cursor image) is drawn, so only it gets frame callbacks.
        if self.session_lock.active() {
            // Each output's own lock surface (M1.6); the cursor on the pointer's.
            let shown = match here.filter(|_| !single) {
                Some(m) => self
                    .session_lock
                    .surface_drawn_for(self.windows.monitor(m).id)
                    .map(|(s, _)| s),
                None => self.lock_keyboard_target(),
            };
            let locker = self.lock_keyboard_target();
            let cursor = self
                .cursor_surface()
                .map(|(s, _)| s)
                .filter(|_| single || here == Some(self.pointer_monitor()))
                .filter(|c| locker.as_ref().is_some_and(|l| same_client(l, c)));
            for surface in shown.into_iter().chain(cursor) {
                send_frames_surface_tree(&surface, output, time, None, |_, _| Some(output.clone()));
            }
            return;
        }
        let stale = |m: usize| {
            self.windows
                .monitor(m)
                .presented_at
                .is_none_or(|at| time.saturating_sub(at) > OWN_OUTPUT_STALE)
        };
        let ids: Vec<(Window, Option<usize>)> = self
            .space
            .elements()
            .map(|w| {
                let id = self.windows.all().find(|m| &m.window == w).map(|m| m.id);
                (w.clone(), id.and_then(|id| self.windows.monitor_of(id)))
            })
            .collect();
        for (window, own) in ids {
            let send = single
                || match (own, here) {
                    (Some(own), Some(here)) if own == here => true,
                    (Some(own), Some(_)) => {
                        stale(own) && self.space.outputs_for_element(&window).contains(output)
                    }
                    _ => true,
                };
            if !send {
                continue;
            }
            window.send_frame(output, time, None, |_, _| Some(output.clone()));
            if let Some(surface) = smithay::wayland::seat::WaylandFocus::wl_surface(&window) {
                crate::traffic::note(&surface, crate::traffic::Kind::Frame);
            }
        }
        let pointer_here = single || here.is_none() || Some(self.pointer_monitor()) == here;
        if pointer_here {
            if let Some((surface, _)) = self.cursor_surface() {
                send_frames_surface_tree(&surface, output, time, None, |_, _| Some(output.clone()));
            }
            if let Some((icon, _)) = self.drag_icon() {
                send_frames_surface_tree(&icon, output, time, None, |_, _| Some(output.clone()));
            }
        }
        for surface in self.layer_surfaces_shown_on(here) {
            send_frames_surface_tree(&surface, output, time, None, |_, _| Some(output.clone()));
            crate::traffic::note(&surface, crate::traffic::Kind::Frame);
        }
        self.space.refresh();
    }

    /// The origin of the monitor being drawn (or the focus monitor): what to take off
    /// global positions (the pointer, the drag icon, X11 windows) to draw them there.
    pub fn draw_offset(&self) -> smithay::utils::Point<i32, smithay::utils::Logical> {
        self.windows.origin.into()
    }

    /// The monitor under the pointer (the active monitor without a pointer).
    pub fn pointer_monitor(&self) -> usize {
        self.seat
            .get_pointer()
            .map(|p| p.current_location())
            .and_then(|at| self.windows.monitor_at(at.x, at.y))
            .unwrap_or(self.windows.active_monitor())
    }

    /// The output of the focus monitor (or of the monitor being drawn; monitors.rs);
    /// the only output in single-output use.
    pub fn output(&self) -> Option<&Output> {
        self.windows.output.as_ref()
    }

    /// The output's scale (Scale S1): 1 without an output.
    pub fn output_scale(&self) -> f64 {
        self.output().map_or(1.0, crate::output::scale_of)
    }

    /// How absolute logical edges become physical pixels at `scale`: pinned to the
    /// output's edges when `scale` is the output's and the layout is on its logical size
    /// (layout::gaps::Px), else plain rounding (an offscreen picture at another scale;
    /// tests that set a layout area of their own).
    pub fn px(&self, scale: f64) -> crate::layout::gaps::Px {
        let output = self.windows.layout.output();
        match self.output() {
            Some(o)
                if crate::output::scale_of(o) == scale
                    && crate::output::logical_size(o) == (output.w, output.h).into() =>
            {
                let physical = crate::output::physical_size(o);
                crate::layout::gaps::Px::pinned(
                    scale,
                    (output.w, output.h),
                    (physical.w, physical.h),
                )
            }
            _ => scale.into(),
        }
    }

    /// Sets the output's scale (one of output::SCALES) and lays out again on the new
    /// logical size; every surface is told the new preferred scale.
    pub fn set_output_scale(&mut self, scale: f64) {
        self.set_monitor_scale(0, scale);
    }

    /// Sets monitor `m`'s scale (one of output::SCALES) and lays it out again on its new
    /// logical size; every surface is told its preferred scale.
    pub fn set_monitor_scale(&mut self, m: usize, scale: f64) {
        let Some(output) = self.windows.monitor(m).output.clone() else {
            return;
        };
        let before = crate::output::scale_of(&output);
        crate::output::set_scale(&output, scale);
        let scale = crate::output::scale_of(&output);
        self.set_monitor_area(m, crate::output::logical_size(&output));
        self.send_preferred_scale_to_all();
        // The cursor's images for the new scale (kept as they are when it did not
        // change: a debug theme override stays).
        if before != scale {
            self.cursor_theme =
                crate::cursor_theme::CursorTheme::at_scale(self.settings.values.cursor_size, scale);
        }
        self.request_redraw();
    }

    /// The output's transform (Orientation): normal without an output.
    pub fn output_transform(&self) -> smithay::utils::Transform {
        self.output().map_or(
            smithay::utils::Transform::Normal,
            crate::output::transform_of,
        )
    }

    /// Sets the output's transform (one of output::TRANSFORMS) and lays out again on
    /// the new logical size (width and height swap between landscape and portrait).
    /// The backends see the new transform on their next frame (the DRM compositor reads
    /// it from the output; the nested window builds its damage tracker again). The
    /// pointer is kept inside the new logical output; it gets no motion event (a
    /// change under a still pointer moves no focus), only the surface under it again.
    #[cfg(test)]
    pub fn set_output_transform(&mut self, transform: smithay::utils::Transform) {
        self.set_monitor_transform(0, transform);
    }

    /// Sets monitor `m`'s transform (`set_output_transform`).
    pub fn set_monitor_transform(&mut self, m: usize, transform: smithay::utils::Transform) {
        let Some(output) = self.windows.monitor(m).output.clone() else {
            return;
        };
        if crate::output::transform_of(&output) == transform {
            return;
        }
        crate::output::set_transform(&output, transform);
        self.set_monitor_area(m, crate::output::logical_size(&output));
        self.keep_pointer_on_output();
        self.request_redraw();
    }
}

fn same_client(
    a: &smithay::reexports::wayland_server::protocol::wl_surface::WlSurface,
    b: &smithay::reexports::wayland_server::protocol::wl_surface::WlSurface,
) -> bool {
    use smithay::reexports::wayland_server::Resource;
    a.id().same_client_as(&b.id())
}

// What `delegate_presentation!` does, with binds counted (limits.rs).
crate::limits::counted_global!(smithay::reexports::wayland_protocols::wp::presentation_time::server::wp_presentation::WpPresentation: u32 => smithay::wayland::presentation::PresentationState);
smithay::reexports::wayland_server::delegate_dispatch!(Sash: [smithay::reexports::wayland_protocols::wp::presentation_time::server::wp_presentation::WpPresentation: u32] => smithay::wayland::presentation::PresentationState);
smithay::reexports::wayland_server::delegate_dispatch!(Sash: [smithay::reexports::wayland_protocols::wp::presentation_time::server::wp_presentation_feedback::WpPresentationFeedback: ()] => smithay::wayland::presentation::PresentationFeedbackState);
