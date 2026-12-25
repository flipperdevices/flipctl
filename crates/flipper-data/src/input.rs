//! The input devices an app can read, as `flipper_sys::input::scan` finds them.

/// What a device is, from the events it says it sends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputKind {
    Keyboard,
    Mouse,
    Touchpad,
    Gamepad,
    /// Keys, but not a keyboard's: a power button, the panel's own buttons.
    Buttons,
    /// A touchscreen, a tablet, a sensor: anything else.
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputDevice {
    /// The event node an app opens: `/dev/input/event3`.
    pub path: String,
    /// What the device calls itself.
    pub name: String,
    pub kind: InputKind,
    /// Part of the Flipper, rather than plugged in or paired.
    pub internal: bool,
}
