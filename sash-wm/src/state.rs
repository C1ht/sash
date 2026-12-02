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
            >(display, crate::trust::shell_only),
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
    pub output: Option<Output>,
    pub windows: Windows,
    pub popups: Popups,
    /// Layer-shell surfaces (layer_shell.rs).
    pub layers: crate::layer_shell::Layers,
    /// Clipboard and drag and drop (M10).
    pub clipboard: crate::data_device::DataDevices,
    pub dmabufs: Dmabufs,
    pub cursor: Cursor,
    /// Set when sash-wm must exit with an error (renderer recovery gave up).
    pub fatal: Option<String>,
    /// The cursor theme (Adwaita, size 24; shapes loaded on first use).
    pub cursor_theme: crate::cursor_theme::CursorTheme,
    /// Snap preview and fullscreen backdrop.
    pub overlay: Overlay,
    /// Server-side decorations: the pointer on them and their buffers.
    pub decorations: crate::decorations::Decorations,
    /// Window titles for the bars (titles.rs).
    pub titles: crate::titles::Titles,
    /// The appearance setting (owner, M18b); until the settings protocol exists, a value
    /// here. Every colour comes from its theme.
    pub appearance: sash_theme::Appearance,
    /// The inactive dim, one of the effect toggles (owner, M18b: default on).
    pub dim: bool,
    /// The accent setting (teal by default; blue is the preset).
    pub accent: sash_theme::Accent,
    /// The settings and sash_settings_v1 (settings.rs).
    pub settings: crate::settings::SettingsState,
    /// Applies the pointer settings to the input devices (the DRM backend sets it).
    pub input_settings: Option<crate::settings::ApplyInput>,
    /// Privileged connections (trust.rs).
    pub trust: crate::trust::Trust,
    /// The shell's window list and sash_shell_v1 (window_list.rs).
    pub window_list: crate::window_list::WindowList,
    /// sash-shell's process (shell_process.rs).
    pub shell_process: crate::shell_process::ShellProcess,
    /// xdg-activation tokens (activation.rs).
    pub activation: smithay::wayland::xdg_activation::XdgActivationState,
    pub keybinds: Keybinds,

    /// Process start; the clock for frame callback timestamps and startup time.
    pub started: Instant,
    pub loop_signal: LoopSignal,
    /// Switches to another VT through the session (DRM backend); None when nested.
    pub vt_switch: Option<Box<dyn FnMut(i32)>>,
    /// wp_presentation, advertised by the DRM backend (real on-screen times).
    pub presentation: Option<PresentationState>,
    pub loop_handle: LoopHandle<'static, Server>,
    redraw: Ping,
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
        let activation =
            smithay::wayland::xdg_activation::XdgActivationState::new::<Sash>(&display_handle);
        let clipboard = crate::data_device::DataDevices::new(&display_handle);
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
            output: None,
            windows: Windows::new(),
            popups: Popups::default(),
            layers: Default::default(),
            clipboard,
            dmabufs: Dmabufs::default(),
            cursor: Cursor::default(),
            cursor_theme: crate::cursor_theme::CursorTheme::system(),
            fatal: None,
            overlay: Overlay::new(),
            decorations: crate::decorations::Decorations::new(),
            titles: Default::default(),
            appearance: sash_theme::Appearance::default(),
            dim: true,
            accent: sash_theme::Accent::default(),
            settings: Default::default(),
            input_settings: None,
            trust: crate::trust::Trust::new(&loop_handle),
            window_list,
            activation,
            shell_process: Default::default(),
            keybinds: Keybinds::new(modifier, socket_name),
            started,
            loop_signal,
            vt_switch: None,
            presentation: None,
            loop_handle,
            redraw,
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
        self.redraw.ping();
    }

    /// Called by the backend when it starts drawing a frame.
    pub fn frame_started(&mut self) {
        self.cursor_frames.frame_started();
    }

    /// Called by the backend after a frame for `output` reached the screen.
    ///
    /// This is the only place clients get frame callbacks, so while the output is not
    /// presenting (for example a hidden nested window) they get none.
    pub fn frame_presented(&mut self, output: &Output) {
        let time = self.started.elapsed();
        for window in self.space.elements() {
            window.send_frame(output, time, None, |_, _| Some(output.clone()));
        }
        if let Some((surface, _)) = self.cursor_surface() {
            send_frames_surface_tree(&surface, output, time, None, |_, _| Some(output.clone()));
        }
        if let Some((icon, _)) = self.drag_icon() {
            send_frames_surface_tree(&icon, output, time, None, |_, _| Some(output.clone()));
        }
        for surface in self.layer_surfaces_shown() {
            send_frames_surface_tree(&surface, output, time, None, |_, _| Some(output.clone()));
        }
        self.space.refresh();
    }
}

// What `delegate_presentation!` does, with binds counted (limits.rs).
crate::limits::counted_global!(smithay::reexports::wayland_protocols::wp::presentation_time::server::wp_presentation::WpPresentation: u32 => smithay::wayland::presentation::PresentationState);
smithay::reexports::wayland_server::delegate_dispatch!(Sash: [smithay::reexports::wayland_protocols::wp::presentation_time::server::wp_presentation::WpPresentation: u32] => smithay::wayland::presentation::PresentationState);
smithay::reexports::wayland_server::delegate_dispatch!(Sash: [smithay::reexports::wayland_protocols::wp::presentation_time::server::wp_presentation_feedback::WpPresentationFeedback: ()] => smithay::wayland::presentation::PresentationFeedbackState);
