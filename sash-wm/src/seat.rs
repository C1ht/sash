// SPDX-License-Identifier: Apache-2.0

//! The seat: keybinds, pointer focus, and forwarding backend input to clients.
//! Keyboard focus follows the layout's focus (see `windows.rs`).

use smithay::{
    backend::input::{
        AbsolutePositionEvent, Axis, ButtonState, Event, InputBackend, InputEvent, KeyState,
        KeyboardKeyEvent, PointerAxisEvent, PointerButtonEvent, PointerMotionEvent,
    },
    input::{
        Seat, SeatHandler, SeatState,
        keyboard::{FilterResult, Keycode, Keysym, KeysymHandle, ModifiersState},
        pointer::{AxisFrame, ButtonEvent, CursorImageStatus, GrabStartData, MotionEvent},
    },
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{Logical, Point, SERIAL_COUNTER, Size},
};

use crate::{
    keybinds::{self, Action},
    state::Sash,
    windows::DragKind,
};

/// A key for the screen reader's path (screen_reader.rs): its keysyms, the X modifier
/// mask and the character it types. Never logged.
fn reader_key(
    code: Keycode,
    key: &KeysymHandle<'_>,
    mods: &ModifiersState,
    released: bool,
    time_msec: u32,
) -> crate::screen_reader::Key {
    use crate::screen_reader::mask;
    let sym = key.modified_sym();
    let state = [
        (mods.shift, mask::SHIFT),
        (mods.caps_lock, mask::LOCK),
        (mods.ctrl, mask::CONTROL),
        (mods.alt, mask::MOD1),
        (mods.num_lock, mask::MOD2),
        (mods.logo, mask::MOD4),
    ]
    .into_iter()
    .filter(|(on, _)| *on)
    .fold(0, |m, (_, bit)| m | bit);
    crate::screen_reader::Key {
        code: code.raw(),
        sym: sym.raw(),
        raw_sym: key
            .raw_latin_sym_or_raw_current_sym()
            .map_or(sym.raw(), |s| s.raw()),
        state,
        unichar: sym.key_char().map_or(0, u32::from),
        released,
        time_msec,
    }
}

/// Linux input event codes (linux/input-event-codes.h).
pub const BTN_LEFT: u32 = 0x110;
pub const BTN_RIGHT: u32 = 0x111;

/// A key press sash-wm keeps: a keybind, or a VT switch for the session.
enum Intercepted {
    Action(Action),
    Vt(i32),
    /// mod+F11 with debug recording on: mark a bug and write a bundle.
    #[cfg(feature = "debug-record")]
    DebugMark,
    /// Escape during a drag and drop: cancel it.
    CancelDrag,
    /// A key for the open window switcher.
    Switcher(SwitcherKey),
    /// A key for the open emoji picker.
    Emoji(crate::emoji::Key),
    /// A key for the held workspace switcher (Q is nothing there).
    WorkspaceSwitcher(SwitcherKey),
}

/// What a key does while the window switcher is open (docs/design.md, "WINDOW
/// SWITCHER").
#[derive(Clone, Copy, Debug)]
enum SwitcherKey {
    Step(isize),
    Close,
    Cancel,
    /// Enter in the switcher the dock menu opened (no Alt to let go of).
    Commit,
    /// Any other key: nothing (and it reaches no app).
    Nothing,
}

impl SeatHandler for Sash {
    type KeyboardFocus = WlSurface;
    type PointerFocus = WlSurface;
    type TouchFocus = WlSurface;

    fn seat_state(&mut self) -> &mut SeatState<Self> {
        &mut self.protocols.seat
    }

    fn cursor_image(&mut self, _seat: &Seat<Self>, image: CursorImageStatus) {
        self.set_cursor(image);
    }

    /// Keyboard focus moved: the selection is offered to the newly focused client only.
    /// While the session lock is active the selection goes to nobody.
    fn focus_changed(&mut self, _seat: &Seat<Self>, focused: Option<&WlSurface>) {
        let focused = focused.filter(|_| !self.session_lock.active());
        self.data_focus_changed(crate::data_device::client_of(focused));
        // The emoji picker was opened for the text field that had the keyboard.
        self.close_emoji_picker();
        self.text_inputs.focus_changed(focused);
    }
}

// What `delegate_seat!` does, with binds counted (limits.rs).
crate::limits::counted_global!(smithay::reexports::wayland_server::protocol::wl_seat::WlSeat: smithay::wayland::seat::SeatGlobalData<Sash> => smithay::input::SeatState<Sash>);
smithay::reexports::wayland_server::delegate_dispatch!(Sash: [smithay::reexports::wayland_server::protocol::wl_seat::WlSeat: smithay::wayland::seat::SeatUserData<Sash>] => smithay::input::SeatState<Sash>);
smithay::reexports::wayland_server::delegate_dispatch!(Sash: [smithay::reexports::wayland_server::protocol::wl_pointer::WlPointer: smithay::wayland::seat::PointerUserData<Sash>] => smithay::input::SeatState<Sash>);
smithay::reexports::wayland_server::delegate_dispatch!(Sash: [smithay::reexports::wayland_server::protocol::wl_keyboard::WlKeyboard: smithay::wayland::seat::KeyboardUserData<Sash>] => smithay::input::SeatState<Sash>);
smithay::reexports::wayland_server::delegate_dispatch!(Sash: [smithay::reexports::wayland_server::protocol::wl_touch::WlTouch: smithay::wayland::seat::TouchUserData<Sash>] => smithay::input::SeatState<Sash>);

impl Sash {
    /// The session is back (a VT switch): keys and buttons whose release was to be
    /// swallowed were let go while away, and their releases never came. Kept, the next
    /// ordinary press of such a key had its release swallowed (the app saw it held),
    /// and a kept button held off focus follows the cursor for good.
    pub fn forget_held_input(&mut self) {
        self.keybinds.swallowed.clear();
        self.windows.swallowed_buttons.clear();
    }

    /// A global point kept on the monitors: inside the union of their logical outputs,
    /// at most w - 1 on each (M1.2; one monitor: its output, as before).
    pub fn clamp_to_monitors(&self, x: f64, y: f64) -> (f64, f64) {
        if self.windows.monitors().len() == 1 {
            let area = self.windows.monitor(0).layout.output();
            return (
                x.clamp(area.x as f64, (area.x + area.w) as f64 - 1.0),
                y.clamp(area.y as f64, (area.y + area.h) as f64 - 1.0),
            );
        }
        crate::monitors::clamp_to_union(&self.windows.monitor_rects(), x, y)
    }

    /// Moves the pointer to `location` (global logical coordinates) and updates pointer
    /// focus. An absolute position: its relative motion is the change since the last one.
    pub fn pointer_moved_to(&mut self, location: Point<f64, Logical>, time_msec: u32) {
        let delta = self.relative_of_absolute(location);
        self.pointer_motion(
            location,
            (delta, delta),
            time_msec,
            u64::from(time_msec) * 1000,
        );
    }

    /// An absolute pointer position from a device that points at the panel as it is
    /// scanned out (a tablet, the nested window, a VM's pointer): `fraction` of the
    /// panel's width and height. The output's transform (Orientation) turns it back
    /// into the upright layout's logical output, kept inside it.
    pub fn pointer_moved_on_panel(&mut self, fraction: Point<f64, Logical>, time_msec: u32) {
        // Several monitors (M1): the device covers the whole desktop (its bounding box,
        // each output upright; the nested split draws them side by side).
        if self.windows.monitors().len() > 1 {
            let rects = self.windows.monitor_rects();
            let (x0, y0) = (
                rects.iter().map(|r| r.x).min().unwrap_or(0),
                rects.iter().map(|r| r.y).min().unwrap_or(0),
            );
            let (x1, y1) = (
                rects.iter().map(|r| r.right()).max().unwrap_or(0),
                rects.iter().map(|r| r.bottom()).max().unwrap_or(0),
            );
            let x = f64::from(x0) + fraction.x * f64::from(x1 - x0);
            let y = f64::from(y0) + fraction.y * f64::from(y1 - y0);
            let (x, y) = self.clamp_to_monitors(x, y);
            self.pointer_moved_to((x, y).into(), time_msec);
            return;
        }
        let area = self.windows.layout.output();
        let transform = self.output_transform();
        let panel = transform.transform_size(Size::<f64, Logical>::from((
            f64::from(area.w),
            f64::from(area.h),
        )));
        let on_panel = Point::<f64, Logical>::from((fraction.x * panel.w, fraction.y * panel.h));
        let location = crate::output::absolute_to_logical(transform, area, on_panel);
        self.pointer_moved_to(location, time_msec);
    }

    /// One pointer motion: `relative` (accelerated, unaccelerated) goes to relative
    /// pointers, then a pointer constraint (pointer_lock.rs) decides where the pointer
    /// goes; a locked pointer stays (no motion, no frame, no focus change).
    fn pointer_motion(
        &mut self,
        location: Point<f64, Logical>,
        relative: (Point<f64, Logical>, Point<f64, Logical>),
        time_msec: u32,
        utime: u64,
    ) {
        // Motion that turns the screen back on (idle.rs) moves nothing.
        if self.idle_input() {
            return;
        }
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        self.send_relative_motion(relative.0, relative.1, utime);
        let Some(location) = self.constrained_motion(location) else {
            pointer.frame(self);
            return;
        };
        // While a popup chain is grabbed, other clients get no pointer events.
        let (after, focus) = self.pointer_hit(location);
        let previous = pointer.current_focus();
        let from = pointer.current_location();
        let moved = from != location;
        // Focus follows the cursor: the window under the old position, at the current
        // geometry (a window that slid under a still pointer is "before" too). The
        // startup position is no position (as for rule A): the first motion enters.
        let before = (moved && self.pointer_has_moved)
            .then(|| self.window_before(from))
            .flatten();
        self.pointer_has_moved |= moved;
        self.note_pointer_target(after, focus.clone(), time_msec);
        let motion = MotionEvent {
            location,
            serial: SERIAL_COUNTER.next_serial(),
            time: time_msec,
        };
        pointer.motion(self, focus, &motion);
        pointer.frame(self);
        if let Some(focus) = pointer.current_focus() {
            crate::traffic::note(&focus, crate::traffic::Kind::Pointer);
        }
        if pointer.current_focus() != previous {
            self.pointer_focus_changed();
        }
        // After the focus change, which resets the cursor to the arrow.
        if !pointer.is_grabbed() {
            self.decoration_hover(location);
        }
        if moved {
            // Real motion makes the monitor under the pointer active (plan, section
            // 2.2); keyboard focus stays where it is.
            if let Some(m) = self.windows.monitor_at(location.x, location.y) {
                self.make_monitor_active(m);
            }
            self.pointer_crossed(before, after);
        }
        #[cfg(feature = "debug-record")]
        if let Some(recorder) = &self.recorder {
            crate::record::Counters::bump(&recorder.counters.position_updates);
        }
        record!(
            self,
            "pointer_position",
            "x" => location.x,
            "y" => location.y,
            "window" => self.window_at(location),
            "grabbed" => pointer.is_grabbed(),
        );
        // A cursor sash-wm draws (a client's cursor surface; on DRM also the arrow)
        // follows the pointer: one frame, merged until the next frame starts.
        let drawn = match self.cursor.image() {
            CursorImageStatus::Surface(_) => true,
            CursorImageStatus::Named(_) => self.draws_named_cursor,
            CursorImageStatus::Hidden => false,
        };
        if moved && drawn && self.cursor_frames.moved() {
            #[cfg(feature = "debug-record")]
            if let Some(recorder) = &self.recorder {
                crate::record::Counters::bump(&recorder.counters.pointer_frame_requests);
            }
            // The outputs the cursor leaves and enters (M1.1).
            if self.windows.monitors().len() == 1 {
                self.request_redraw();
            } else {
                for at in [from, location] {
                    if let Some(m) = self.windows.monitor_at(at.x, at.y) {
                        self.request_redraw_on(m);
                    }
                }
            }
        }
        self.refresh_pointer_constraint();
    }

    /// Relative motion (libinput): moves the pointer by `delta`, kept on the output. At
    /// an edge the clamped position stays where it was, which is no motion. (Tests; the
    /// backend gives the unaccelerated delta too, `pointer_moved_relative`.)
    #[cfg(test)]
    pub fn pointer_moved_by(&mut self, delta: Point<f64, Logical>, time_msec: u32) {
        self.pointer_moved_relative(delta, delta, time_msec, u64::from(time_msec) * 1000);
    }

    /// Relative motion with its unaccelerated delta and its time in microseconds (for
    /// relative pointers). Pinned at an edge the pointer does not move, but relative
    /// motion is still sent.
    pub fn pointer_moved_relative(
        &mut self,
        delta: Point<f64, Logical>,
        unaccelerated: Point<f64, Logical>,
        time_msec: u32,
        utime: u64,
    ) {
        self.note_relative_input();
        let (Some(pointer), Some(_)) = (self.seat.get_pointer(), self.output()) else {
            return;
        };
        // The union of the monitors' logical outputs (round(physical / scale); Smithay's
        // own output geometry rounds up): the pointer crosses where two touch and stops
        // on outer edges (M1.2).
        let moved = pointer.current_location() + delta;
        let (x, y) = self.clamp_to_monitors(moved.x, moved.y);
        self.pointer_motion((x, y).into(), (delta, unaccelerated), time_msec, utime);
    }

    /// Handles a key press or release: runs a keybind, or forwards it to the focused
    /// client. A key whose press ran a keybind has its release swallowed too.
    /// A key can open or close the window switcher or move focus: the pointer
    /// constraint is decided again.
    pub fn key(&mut self, code: Keycode, key_state: KeyState, time_msec: u32) {
        self.key_unconstrained(code, key_state, time_msec);
        self.refresh_pointer_constraint();
    }

    fn key_unconstrained(&mut self, code: Keycode, key_state: KeyState, time_msec: u32) {
        let Some(keyboard) = self.seat.get_keyboard() else {
            return;
        };
        // A press that turns the screen back on (idle.rs) reaches no client and runs no
        // keybind (only the VT switch, below, still works); its release is kept too.
        let wake = self.idle_input() && key_state == KeyState::Pressed;
        let modifier = self.keybinds.modifier;
        let serial = SERIAL_COUNTER.next_serial();
        let focus = keyboard.current_focus();
        let action = keyboard.input(
            self,
            code,
            key_state,
            serial,
            time_msec,
            |state, mods, key| {
                // While the session lock is active (a password being typed) no key is
                // recorded at all, not even as "printable" with its time.
                #[cfg(feature = "debug-record")]
                let recording = !state.session_lock.active() && !state.greeter_mode();
                #[cfg(not(feature = "debug-record"))]
                let recording = false;
                if recording {
                record!(
                    state,
                    "key",
                    "pressed" => key_state == KeyState::Pressed,
                    "key" => crate::record::key_label(
                        key.modified_sym(),
                        mods,
                        state.recorder.as_ref().is_some_and(|r| r.keys_full()),
                    ),
                    "mods" => crate::record::mods_json(mods),
                );
                }
                match key_state {
                    KeyState::Pressed => {
                        // The launcher's "mod tapped alone" (launcher.key): the mod key
                        // pressed with nothing else held arms it; any other key disarms it.
                        state.keybinds.tap = (modifier.is_key(key.modified_sym())
                            && modifier.alone(mods)
                            && !wake)
                            .then_some(code);
                        // Ctrl+Alt+F1..F12 (the keymap's VT switch keys) go to the session
                        // first, so the keyboard can never be trapped (DRM backend only).
                        let sym = key.modified_sym().raw();
                        let first = Keysym::XF86_Switch_VT_1.raw();
                        if state.vt_switch.is_some() && (first..first + 12).contains(&sym) {
                            state.keybinds.swallowed.push(code);
                            return FilterResult::Intercept(Some(Intercepted::Vt(
                                (sym - first + 1) as i32,
                            )));
                        }
                        if wake {
                            state.keybinds.swallowed.push(code);
                            return FilterResult::Intercept(None);
                        }
                        // The keys that come before the screen reader's grabs (owner,
                        // 2026-12-20): quit, the recovery keys and its own toggle.
                        let raw = key.raw_latin_sym_or_raw_current_sym();
                        let first = keybinds::lookup(modifier, mods, raw)
                            .filter(|a| a.before_screen_reader());
                        // While the session lock is active every key but the VT
                        // switch and the screen reader's toggle goes to the lock
                        // surface: no other keybind, global or not. The screen reader
                        // still hears keys that type nothing (and holds back its own).
                        if state.session_lock.active() {
                            if first == Some(keybinds::Action::ToggleScreenReader) {
                                let k = reader_key(code, &key, mods, false, time_msec);
                                state.screen_reader_key(&k, true, false);
                                state.keybinds.swallowed.push(code);
                                return FilterResult::Intercept(Some(Intercepted::Action(
                                    keybinds::Action::ToggleScreenReader,
                                )));
                            }
                            let k = reader_key(code, &key, mods, false, time_msec);
                            if state.screen_reader_key(&k, true, true) {
                                return FilterResult::Intercept(None);
                            }
                            return FilterResult::Forward;
                        }
                        // The login screen (greeter mode) likewise: every key goes to
                        // it, but quit in debug builds.
                        if state.greeter_mode() {
                            if cfg!(debug_assertions)
                                && keybinds::lookup(
                                    modifier,
                                    mods,
                                    key.raw_latin_sym_or_raw_current_sym(),
                                ) == Some(keybinds::Action::Quit)
                            {
                                state.keybinds.swallowed.push(code);
                                return FilterResult::Intercept(Some(Intercepted::Action(
                                    keybinds::Action::Quit,
                                )));
                            }
                            return FilterResult::Forward;
                        }
                        // The screen reader's grabs, before Sash's keybinds (never the
                        // keys that come first). Not in greeter mode (no screen reader).
                        let secure = state.secure_input(focus.as_ref());
                        let k = reader_key(code, &key, mods, false, time_msec);
                        if state.screen_reader_key(&k, secure, first.is_none()) {
                            return FilterResult::Intercept(None);
                        }
                        // The open window switcher takes Tab, the arrows, Q and Esc; any
                        // other key does nothing. Modifiers still reach the app. Opened
                        // by the dock menu (sticky), Enter chooses and Up and Down move.
                        if state.switcher.is_open() {
                            if key.modified_sym().is_modifier_key() {
                                return FilterResult::Forward;
                            }
                            let back = if mods.shift { -1 } else { 1 };
                            let sticky = state.switcher.sticky();
                            let op = match key.raw_latin_sym_or_raw_current_sym() {
                                Some(Keysym::Tab) => SwitcherKey::Step(back),
                                Some(Keysym::Right) => SwitcherKey::Step(1),
                                Some(Keysym::Left) => SwitcherKey::Step(-1),
                                Some(Keysym::Down) if sticky => SwitcherKey::Step(1),
                                Some(Keysym::Up) if sticky => SwitcherKey::Step(-1),
                                Some(Keysym::Return | Keysym::KP_Enter) if sticky => {
                                    SwitcherKey::Commit
                                }
                                Some(Keysym::q) => SwitcherKey::Close,
                                Some(Keysym::Escape) => SwitcherKey::Cancel,
                                _ => SwitcherKey::Nothing,
                            };
                            state.keybinds.swallowed.push(code);
                            return FilterResult::Intercept(Some(Intercepted::Switcher(op)));
                        }
                        // The held workspace switcher likewise: Tab, the arrows, Esc.
                        if state.workspace_switcher.is_held() {
                            if key.modified_sym().is_modifier_key() {
                                return FilterResult::Forward;
                            }
                            let back = if mods.shift { -1 } else { 1 };
                            let op = match key.raw_latin_sym_or_raw_current_sym() {
                                Some(Keysym::Tab) => SwitcherKey::Step(back),
                                Some(Keysym::Right | Keysym::Down) => SwitcherKey::Step(1),
                                Some(Keysym::Left | Keysym::Up) => SwitcherKey::Step(-1),
                                Some(Keysym::Escape) => SwitcherKey::Cancel,
                                _ => SwitcherKey::Nothing,
                            };
                            state.keybinds.swallowed.push(code);
                            return FilterResult::Intercept(Some(
                                Intercepted::WorkspaceSwitcher(op),
                            ));
                        }
                        // Escape cancels a drag and drop (never delivered).
                        if state.clipboard.drag.is_some() && key.modified_sym() == Keysym::Escape {
                            state.keybinds.swallowed.push(code);
                            return FilterResult::Intercept(Some(Intercepted::CancelDrag));
                        }
                        // mod+F11 marks a bug for the debug recorder (never a client's key).
                        #[cfg(feature = "debug-record")]
                        if state.recorder.is_some()
                            && modifier.held(mods)
                            && key.modified_sym() == Keysym::F11
                        {
                            state.keybinds.swallowed.push(code);
                            return FilterResult::Intercept(Some(Intercepted::DebugMark));
                        }
                        let sym = key.raw_latin_sym_or_raw_current_sym();
                        let found = keybinds::with_launcher_key(
                            state.settings.values.launcher_key,
                            mods,
                            sym,
                            keybinds::lookup(modifier, mods, sym),
                        );
                        // The open emoji picker takes every key that is no keybind (Alt+Down
                        // always, its skin tones); modifiers still reach the app.
                        if state.emoji.is_open() && !key.modified_sym().is_modifier_key() {
                            let tones = sym == Some(Keysym::Down) && mods.alt && !mods.ctrl;
                            if found.is_none() || tones {
                                state.keybinds.swallowed.push(code);
                                return FilterResult::Intercept(Some(Intercepted::Emoji(
                                    crate::emoji::Key::new(code.raw(), key.modified_sym(), mods),
                                )));
                            }
                        }
                        match found {
                            // While an exclusive layer surface holds the keyboard,
                            // window keybinds do nothing (the key is still kept). mod+T
                            // closes the shell's launcher and panels, never a question.
                            Some(action)
                                if !action.is_global()
                                    && state.exclusive_layer().is_some()
                                    && !(action == Action::FocusDock
                                        && state.exclusive_gives_way()) =>
                            {
                                state.keybinds.swallowed.push(code);
                                tracing::debug!(?action, "keybind blocked: exclusive layer surface");
                                record!(state, "keybind_blocked", "action" => format!("{action:?}"));
                                FilterResult::Intercept(None)
                            }
                            Some(action) => {
                                state.keybinds.swallowed.push(code);
                                FilterResult::Intercept(Some(Intercepted::Action(action)))
                            }
                            None => {
                                // A key press can justify a popup grab (keyboard menus).
                                if let Some(focus) = &focus {
                                    state.popups.note_key_press(serial, focus.clone());
                                }
                                state.focus.note_delivered(key.modified_sym());
                                FilterResult::Forward
                            }
                        }
                    }
                    KeyState::Released => {
                        state.emoji_key_released(code.raw());
                        // The screen reader hears the release; one whose press it held
                        // back is held back too.
                        if !state.greeter_mode() {
                            let secure = state.secure_input(focus.as_ref());
                            let k = reader_key(code, &key, mods, true, time_msec);
                            if state.screen_reader_key(&k, secure, true) {
                                return FilterResult::Intercept(None);
                            }
                        }
                        // The mod key let go with nothing pressed since: the launcher,
                        // once the release went to the client (it saw the press).
                        if state.keybinds.tap.take() == Some(code)
                            && state.settings.values.launcher_key
                                == crate::settings::LauncherKey::Super
                            && !state.session_lock.active()
                            && !state.greeter_mode()
                            && !state.switcher.is_open()
                            && !state.workspace_switcher.is_held()
                        {
                            state.keybinds.tapped = true;
                        }
                        let swallowed = &mut state.keybinds.swallowed;
                        match swallowed.iter().position(|c| *c == code) {
                            Some(index) => {
                                swallowed.swap_remove(index);
                                FilterResult::Intercept(None)
                            }
                            // A release is not a keystroke (owner, 2026-12-13): the
                            // release of the Enter that launched an app must not
                            // cancel the launch's exemption from the typing guard.
                            None => FilterResult::Forward,
                        }
                    }
                }
            },
        );
        // Forwarded to the focused client: counted (traffic.rs).
        if action.is_none()
            && let Some(focus) = &focus
        {
            crate::traffic::note(focus, crate::traffic::Kind::Keyboard);
        }
        match action.flatten() {
            Some(Intercepted::Action(action)) => {
                record!(self, "keybind", "action" => format!("{action:?}"));
                // A keybind that changes focus cancels a drag and drop first.
                if action.changes_focus() {
                    self.cancel_drag("focus keybind");
                }
                self.run_action(action)
            }
            Some(Intercepted::CancelDrag) => self.cancel_drag("Escape"),
            Some(Intercepted::Switcher(op)) => match op {
                SwitcherKey::Step(step) => self.switcher_step(step),
                SwitcherKey::Close => self.switcher_close_selected(),
                SwitcherKey::Cancel => self.switcher_cancel(),
                SwitcherKey::Commit => self.switcher_commit(),
                SwitcherKey::Nothing => {}
            },
            Some(Intercepted::Emoji(key)) => self.emoji_key(key),
            Some(Intercepted::WorkspaceSwitcher(op)) => match op {
                SwitcherKey::Step(step) => {
                    if let Some(hold) = self.workspace_switcher.hold() {
                        self.workspace_switcher_step(step, hold);
                    }
                }
                SwitcherKey::Cancel => self.workspace_switcher_cancel(),
                SwitcherKey::Close | SwitcherKey::Commit | SwitcherKey::Nothing => {}
            },
            #[cfg(feature = "debug-record")]
            Some(Intercepted::DebugMark) => crate::record::mark(self),
            Some(Intercepted::Vt(vt)) => {
                if let Some(switch) = self.vt_switch.as_mut() {
                    tracing::info!(vt, "switching VT");
                    switch(vt);
                }
            }
            None => {}
        }
        if std::mem::take(&mut self.keybinds.tapped) {
            record!(self, "keybind", "action" => format!("{:?}", keybinds::Action::ToggleLauncher));
            self.run_action(keybinds::Action::ToggleLauncher);
        }
        // Letting go of Alt switches to the selected window.
        if self.switcher.is_open() && !self.switcher.sticky() && !keyboard.modifier_state().alt {
            self.switcher_commit();
        }
        // Letting go of the key that holds the workspace switcher switches.
        let mods = keyboard.modifier_state();
        match self.workspace_switcher.hold() {
            Some(crate::workspace_switcher::Hold::Logo) if !mods.logo => {
                self.workspace_switcher_commit();
            }
            Some(crate::workspace_switcher::Hold::Alt) if !mods.alt => {
                self.workspace_switcher_commit();
            }
            _ => {}
        }
    }

    /// Whether Shift is held (a dragged tile floats at the release instead of tiling).
    pub fn shift_held(&self) -> bool {
        self.seat
            .get_keyboard()
            .is_some_and(|k| k.modifier_state().shift)
    }

    /// Handles a pointer button. A plain press on a window focuses and raises it and is
    /// delivered. mod+left-drag moves and mod+right-drag resizes; mod+clicks are never
    /// delivered, nor are their releases. While a popup chain is grabbed, a press
    /// outside it dismisses it and is not delivered; a mod+click dismisses it too,
    /// except a resize of its own window.
    /// A button can start or end a grab: the pointer constraint is decided again.
    pub fn pointer_button(&mut self, button: u32, state: ButtonState, time_msec: u32) {
        self.pointer_button_unconstrained(button, state, time_msec);
        self.refresh_pointer_constraint();
    }

    fn pointer_button_unconstrained(&mut self, button: u32, state: ButtonState, time_msec: u32) {
        // A click while mod is held is no tap of it (mod+drag).
        if state == ButtonState::Pressed {
            self.keybinds.tap = None;
        }
        // A press that turns the screen back on (idle.rs) reaches nothing, nor its
        // release.
        if self.idle_input() && state == ButtonState::Pressed {
            self.windows.swallowed_buttons.push(button);
            return;
        }
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        let serial = SERIAL_COUNTER.next_serial();
        let location = pointer.current_location();
        record!(
            self,
            "pointer_button",
            "button" => button,
            "pressed" => state == ButtonState::Pressed,
            "x" => location.x,
            "y" => location.y,
        );
        match state {
            // While the session lock is active a press goes to the lock surface, and
            // nothing else happens (no mouse binding, no focus, no decoration).
            ButtonState::Pressed if self.session_lock.active() || self.greeter_mode() => {}
            // While the window switcher shows, a press on its panel is the shell's (no
            // binding, no focus); any other press reaches nothing.
            ButtonState::Pressed if self.switcher.shown() => {
                if !self.on_switcher(location) {
                    self.windows.swallowed_buttons.push(button);
                    // The one the dock menu opened ends there (no Alt to let go of).
                    if self.switcher.sticky() {
                        self.switcher_cancel();
                    }
                    return;
                }
            }
            // The held workspace switcher likewise.
            ButtonState::Pressed if self.workspace_switcher.held_shown() => {
                if !self.on_workspace_switcher(location) {
                    self.windows.swallowed_buttons.push(button);
                    return;
                }
            }
            // A press on the emoji picker is the shell's: no binding, and the keyboard
            // stays with the app.
            ButtonState::Pressed if self.on_emoji_picker(location) => {}
            ButtonState::Pressed if !pointer.is_grabbed() => {
                // Anywhere else it closes the picker, and does what it always does.
                self.close_emoji_picker();
                // The launcher's dismiss grab (sash_shell_v1): a press outside it closes
                // it and reaches nothing.
                if self.dismiss_grab_press(location) {
                    self.windows.swallowed_buttons.push(button);
                    return;
                }
                let mods = self
                    .seat
                    .get_keyboard()
                    .map(|k| k.modifier_state())
                    .unwrap_or_default();
                let modifier = self.keybinds.modifier;
                let under = self.window_at(location);
                let grab_window = self
                    .popups
                    .grab_root()
                    .and_then(|root| self.windows.by_surface(&root).map(|m| m.id));
                // A grabbed chain on a window or a layer surface (the dock's menu).
                let grabbed = self.popups.grab_root().is_some();
                if modifier.held(&mods) {
                    // Every mod+click is kept from clients, bound or not.
                    self.windows.swallowed_buttons.push(button);
                    // Window mouse bindings do nothing under an exclusive layer surface.
                    if self.exclusive_layer().is_some() {
                        return;
                    }
                    let action = keybinds::lookup_button(modifier, &mods, button);
                    // A resize keeps the window's popups (they follow it); any other
                    // mod+click dismisses them, and a grabbed chain elsewhere.
                    let resize = action == Some(Action::ResizeDrag);
                    if !(resize && grab_window.is_some() && grab_window == under) {
                        self.dismiss_grab();
                    }
                    if !resize && let Some(window) = under {
                        self.dismiss_popups(window);
                    }
                    let kind = match action {
                        Some(Action::MoveDrag) => Some(DragKind::Move),
                        Some(Action::ResizeDrag) => under
                            .and_then(|w| self.resize_edges_at(w, location))
                            .map(DragKind::Resize),
                        _ => None,
                    };
                    if let (Some(window), Some(kind)) = (under, kind) {
                        let start = GrabStartData {
                            focus: None,
                            button,
                            location,
                        };
                        self.start_pointer_drag(window, kind, start, serial);
                    }
                    return;
                }
                // A press on decorations is the compositor's (never delivered).
                if !grabbed && let Some((window, part)) = self.decoration_at(location) {
                    self.windows.swallowed_buttons.push(button);
                    self.decoration_press(window, part, button, location, serial);
                    return;
                }
                if grabbed {
                    let in_chain = self
                        .surface_at(location)
                        .is_some_and(|(surface, _)| self.popups.in_grab_chain(&surface));
                    if !in_chain {
                        // Outside the grabbed chain: dismiss it; the click is not
                        // delivered, nor its release.
                        self.dismiss_grab();
                        self.windows.swallowed_buttons.push(button);
                        return;
                    }
                } else if under.is_none()
                    && self.layer_above(location).is_none()
                    && self
                        .windows
                        .layout
                        .gap_owner(location.x.floor() as i32, location.y.floor() as i32)
                        .is_some()
                {
                    // A gap belongs to nothing (M15b): a press there focuses nothing and
                    // reaches no client, not even the wallpaper under it (the desktop's
                    // items hidden by the tile).
                    self.windows.swallowed_buttons.push(button);
                    return;
                } else if keybinds::lookup_button(modifier, &mods, button)
                    == Some(Action::ClickFocus)
                {
                    if let Some(window) = under {
                        record_context!(self, "click");
                        self.focus_window(window);
                    } else if let Some(layer) = self.layer_at(location) {
                        self.layer_clicked(layer);
                    }
                }
                if let Some(focus) = pointer.current_focus() {
                    self.popups.note_button_press(serial, focus);
                }
            }
            ButtonState::Released => {
                self.decoration_release(button, location);
                let swallowed = &mut self.windows.swallowed_buttons;
                if let Some(index) = swallowed.iter().position(|b| *b == button) {
                    swallowed.swap_remove(index);
                    // A drag grab still needs the release to end.
                    if !pointer.is_grabbed() {
                        return;
                    }
                }
            }
            ButtonState::Pressed => {}
        }
        if state == ButtonState::Pressed
            && !pointer.is_grabbed()
            && let Some(focus) = pointer.current_focus()
        {
            let mods = self
                .seat
                .get_keyboard()
                .map(|k| k.modifier_state())
                .unwrap_or_default();
            self.send_press_modifiers(&focus, mods.shift, mods.ctrl, mods.alt);
        }
        let event = ButtonEvent {
            button,
            state,
            serial,
            time: time_msec,
        };
        pointer.button(self, &event);
        pointer.frame(self);
        if let Some(focus) = pointer.current_focus() {
            crate::traffic::note(&focus, crate::traffic::Kind::Pointer);
        }
    }

    /// Counts a pointer event from the backend (debug recording).
    fn count_pointer_in(&self) {
        #[cfg(feature = "debug-record")]
        if let Some(recorder) = &self.recorder {
            crate::record::Counters::bump(&recorder.counters.pointer_in);
        }
    }

    /// Forwards one input event from the backend to the focused clients.
    pub fn handle_input<B: InputBackend>(&mut self, event: InputEvent<B>) {
        // The login is over (greeter.rs): only the VT switch keys still do something.
        if self.login_is_over() && !matches!(event, InputEvent::Keyboard { .. }) {
            return;
        }
        match event {
            InputEvent::Keyboard { event } => {
                self.key(event.key_code(), event.state(), event.time_msec());
            }
            InputEvent::PointerMotionAbsolute { event } => {
                if self.output().is_none() {
                    return;
                }
                // Where on the panel, as a fraction of its width and height.
                let on_panel = event.position_transformed((1, 1).into());
                self.count_pointer_in();
                record!(self, "pointer_in", "type" => "absolute", "x" => event.x(), "y" => event.y());
                self.pointer_moved_on_panel(on_panel, event.time_msec());
            }
            InputEvent::PointerMotion { event } => {
                self.count_pointer_in();
                record!(
                    self,
                    "pointer_in",
                    "type" => "relative",
                    "dx" => event.delta_x(),
                    "dy" => event.delta_y(),
                    "dx_unaccel" => event.delta_x_unaccel(),
                    "dy_unaccel" => event.delta_y_unaccel(),
                );
                self.pointer_moved_relative(
                    event.delta(),
                    event.delta_unaccel(),
                    event.time_msec(),
                    event.time(),
                );
            }
            InputEvent::PointerButton { event } => {
                self.count_pointer_in();
                record!(
                    self,
                    "pointer_in",
                    "type" => "button",
                    "button" => event.button_code(),
                    "pressed" => event.state() == ButtonState::Pressed,
                );
                self.pointer_button(event.button_code(), event.state(), event.time_msec());
            }
            InputEvent::PointerAxis { event } => {
                self.count_pointer_in();
                record!(
                    self,
                    "pointer_in",
                    "type" => "axis",
                    "vertical" => event.amount(Axis::Vertical),
                    "horizontal" => event.amount(Axis::Horizontal),
                );
                let mut frame = AxisFrame::new(event.time_msec()).source(event.source());
                for axis in [Axis::Horizontal, Axis::Vertical] {
                    if let Some(amount) = event.amount(axis) {
                        frame = frame.value(axis, amount);
                    }
                    if let Some(steps) = event.amount_v120(axis) {
                        frame = frame.v120(axis, steps as i32);
                    }
                }
                self.pointer_axis(frame);
            }
            // Not handled otherwise, but input all the same: the idle clock starts again
            // (and the screen turns on).
            InputEvent::TouchDown { .. }
            | InputEvent::TouchMotion { .. }
            | InputEvent::TouchUp { .. }
            | InputEvent::GestureSwipeBegin { .. }
            | InputEvent::GestureSwipeUpdate { .. }
            | InputEvent::GesturePinchBegin { .. }
            | InputEvent::GesturePinchUpdate { .. }
            | InputEvent::GestureHoldBegin { .. }
            | InputEvent::TabletToolAxis { .. }
            | InputEvent::TabletToolProximity { .. }
            | InputEvent::TabletToolTip { .. }
            | InputEvent::TabletToolButton { .. } => {
                self.idle_input();
            }
            _ => {}
        }
    }

    /// Scrolling, to the client under the pointer; scrolling that turns the screen
    /// back on (idle.rs) reaches nothing.
    pub fn pointer_axis(&mut self, frame: AxisFrame) {
        // Scrolling while mod is held is no tap of it.
        self.keybinds.tap = None;
        if self.idle_input() {
            return;
        }
        // mod+scroll wheel switches workspaces and reaches no client.
        if self.workspace_scroll(&frame) {
            return;
        }
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        let frame = scaled_scroll(frame, self.settings.values.scroll_speed);
        pointer.axis(self, frame);
        pointer.frame(self);
        if let Some(focus) = pointer.current_focus() {
            crate::traffic::note(&focus, crate::traffic::Kind::Pointer);
        }
    }
}

/// Scrolling scaled by the scroll speed setting (percent): the amounts and the wheel's
/// 120ths alike, so smooth and stepped clients follow it the same way. 100 changes
/// nothing.
pub fn scaled_scroll(mut frame: AxisFrame, percent: u32) -> AxisFrame {
    if percent == 100 {
        return frame;
    }
    let f = f64::from(percent) / 100.0;
    frame.axis = (frame.axis.0 * f, frame.axis.1 * f);
    frame.v120 = frame.v120.map(|(h, v)| {
        let scale = |n: i32| (f64::from(n) * f).round() as i32;
        (scale(h), scale(v))
    });
    frame
}
