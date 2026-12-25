// SPDX-License-Identifier: Apache-2.0

//! What a login screen that is over still does with real input events (seat.rs,
//! `handle_input`): the keyboard only, for the keys that switch the VT.

use std::path::PathBuf;

use smithay::backend::input::{
    ButtonState, Device, DeviceCapability, Event, InputBackend, InputEvent, KeyState,
    KeyboardKeyEvent, Keycode, PointerButtonEvent, UnusedEvent,
};

use super::harness::Harness;

struct Fake;

#[derive(PartialEq, Eq, Hash)]
struct NoDevice;

impl Device for NoDevice {
    fn id(&self) -> String {
        String::new()
    }
    fn name(&self) -> String {
        String::new()
    }
    fn has_capability(&self, _: DeviceCapability) -> bool {
        true
    }
    fn usb_id(&self) -> Option<(u32, u32)> {
        None
    }
    fn syspath(&self) -> Option<PathBuf> {
        None
    }
}

/// A key (evdev code) or a button.
struct Press(u32, bool);

impl Event<Fake> for Press {
    fn time(&self) -> u64 {
        1_000
    }
    fn device(&self) -> NoDevice {
        NoDevice
    }
}

impl KeyboardKeyEvent<Fake> for Press {
    fn key_code(&self) -> Keycode {
        (self.0 + 8).into()
    }
    fn state(&self) -> KeyState {
        [KeyState::Released, KeyState::Pressed][usize::from(self.1)]
    }
    fn count(&self) -> u32 {
        1
    }
}

impl PointerButtonEvent<Fake> for Press {
    fn button_code(&self) -> u32 {
        self.0
    }
    fn state(&self) -> ButtonState {
        [ButtonState::Released, ButtonState::Pressed][usize::from(self.1)]
    }
}

impl InputBackend for Fake {
    type Device = NoDevice;
    type KeyboardKeyEvent = Press;
    type PointerAxisEvent = UnusedEvent;
    type PointerButtonEvent = Press;
    type PointerMotionEvent = UnusedEvent;
    type PointerMotionAbsoluteEvent = UnusedEvent;
    type GestureSwipeBeginEvent = UnusedEvent;
    type GestureSwipeUpdateEvent = UnusedEvent;
    type GestureSwipeEndEvent = UnusedEvent;
    type GesturePinchBeginEvent = UnusedEvent;
    type GesturePinchUpdateEvent = UnusedEvent;
    type GesturePinchEndEvent = UnusedEvent;
    type GestureHoldBeginEvent = UnusedEvent;
    type GestureHoldEndEvent = UnusedEvent;
    type TouchDownEvent = UnusedEvent;
    type TouchUpEvent = UnusedEvent;
    type TouchMotionEvent = UnusedEvent;
    type TouchCancelEvent = UnusedEvent;
    type TouchFrameEvent = UnusedEvent;
    type TabletToolAxisEvent = UnusedEvent;
    type TabletToolProximityEvent = UnusedEvent;
    type TabletToolTipEvent = UnusedEvent;
    type TabletToolButtonEvent = UnusedEvent;
    type SwitchToggleEvent = UnusedEvent;
    type SpecialEvent = ();
}

#[test]
fn after_the_login_only_the_keyboard_is_heard() {
    let mut harness = Harness::new();
    let state = &mut harness.server.state;
    state.enter_greeter_mode(None);
    state.login_screen_stays();
    let button = |down| InputEvent::<Fake>::PointerButton {
        event: Press(crate::seat::BTN_LEFT, down),
    };
    let pressed = |state: &crate::state::Sash| {
        let pointer = state.seat.get_pointer().expect("a pointer");
        pointer.is_grabbed()
    };
    state.handle_input(button(true));
    assert!(pressed(state), "before the login's end it is");
    state.handle_input(button(false));
    assert!(!pressed(state));

    state.greeter.as_mut().unwrap().pid = Some(4242);
    state.greeter_exited(4242, true);
    assert!(state.login_is_over());
    state.handle_input(button(true));
    assert!(!pressed(state), "a button is nothing any more");
    let switched = std::rc::Rc::new(std::cell::Cell::new(0));
    let seen = switched.clone();
    state.vt_switch = Some(Box::new(move |vt| seen.set(vt)));
    let (ctrl, alt, f3) = (29, 56, 61);
    for key in [ctrl, alt, f3] {
        state.handle_input(InputEvent::<Fake>::Keyboard {
            event: Press(key, true),
        });
    }
    assert_eq!(switched.get(), 3, "the VT keys still work");
}
