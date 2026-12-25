//! A row that chooses one device: where sound goes, which disk, which network.
//!
//! The dropdown settings row with the device's icon in the chip before its name,
//! the two centred together. Left and Right step through the devices and there is
//! no list on OK, so the row is all there is. Each kind of device has a module that
//! turns what the system lists into `Device`s (`audio`, `storage`, `network`); this
//! one keeps the choice and lays the row out.

use flipper_gfx::font::{fit, tw};
use flipper_gfx::theme::metric;

/// What a device is, which is the icon its row draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Anything else, by its name alone and with no icon.
    Other = 0,
    Speaker = 1,
    Headphones = 2,
    Hdmi = 3,
    DisplayPort = 4,
    Mic = 5,
    Headset = 6,
    /// The board's own storage: UFS or eMMC.
    Internal = 7,
    SdCard = 8,
    UsbDrive = 9,
    Wifi = 10,
    Ethernet = 11,
    Modem = 12,
    /// A network over USB: a phone sharing its connection.
    UsbNet = 13,
    Keyboard = 14,
    Mouse = 15,
    Touchpad = 16,
    Gamepad = 17,
    /// A Bluetooth device of no class with an icon of its own.
    Bluetooth = 18,
    Phone = 19,
    /// A UART on the external GPIO header.
    HeaderUart = 20,
    /// A USB serial adapter.
    UsbSerial = 21,
}

impl Kind {
    /// The icon's width, `0` for none. The sprites are flipper-ui's
    /// `assets/icons/device_*.png`, and its device test holds the two to each other.
    pub fn icon_w(self) -> i32 {
        match self {
            Kind::Other => 0,
            Kind::Speaker | Kind::Headphones | Kind::Headset => 9,
            Kind::Hdmi | Kind::DisplayPort | Kind::UsbDrive => 10,
            Kind::Mic => 7,
            Kind::Internal | Kind::Wifi | Kind::Ethernet => 9,
            Kind::SdCard | Kind::Modem | Kind::UsbNet => 8,
            Kind::Keyboard | Kind::Gamepad | Kind::UsbSerial => 11,
            Kind::Mouse | Kind::Phone => 6,
            Kind::Bluetooth => 5,
            Kind::Touchpad | Kind::HeaderUart => 9,
        }
    }
}

/// One device as a selector offers it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    /// What the system calls it, which is what the app opens: a sink, a disk, an
    /// interface.
    pub name: String,
    pub label: String,
    pub kind: Kind,
}

/// Devices that share a label are told apart by number, the second on: "USB
/// Drive", "USB Drive 2".
pub fn numbered(mut devices: Vec<Device>) -> Vec<Device> {
    let labels: Vec<String> = devices.iter().map(|d| d.label.clone()).collect();
    for (i, device) in devices.iter_mut().enumerate() {
        let before = labels[..i].iter().filter(|l| **l == labels[i]).count();
        if before > 0 {
            device.label = format!("{} {}", labels[i], before + 1);
        }
    }
    devices
}

/// One selector: its devices and which of them is chosen.
#[derive(Clone, Debug, Default)]
pub struct Selector {
    devices: Vec<Device>,
    chosen: usize,
}

impl Selector {
    pub fn new(devices: Vec<Device>) -> Self {
        Self { devices, chosen: 0 }
    }

    pub fn devices(&self) -> &[Device] {
        &self.devices
    }

    /// The chosen device, `None` only while nothing has been listed.
    pub fn current(&self) -> Option<&Device> {
        self.devices.get(self.chosen)
    }

    /// A new list. The chosen device stays chosen while it is listed, and when it
    /// goes the choice comes back to the first, which is the panel: a plug in the
    /// jack swaps the speaker for the headphones, and a choice of the one follows
    /// to the other. Says whether the chosen device changed, which is the app's cue
    /// to move its stream.
    pub fn update(&mut self, devices: Vec<Device>) -> bool {
        let was = self.current().map(|d| d.name.clone());
        self.chosen =
            was.as_ref().and_then(|name| devices.iter().position(|d| d.name == *name)).unwrap_or(0);
        self.devices = devices;
        self.current().map(|d| &d.name) != was.as_ref()
    }

    /// Left or Right, round at the ends. Says whether the choice changed.
    pub fn step(&mut self, forward: bool) -> bool {
        let n = self.devices.len();
        if n < 2 {
            return false;
        }
        self.chosen = if forward { (self.chosen + 1) % n } else { (self.chosen + n - 1) % n };
        true
    }

    /// Choose a device by its name, if it is listed.
    pub fn choose(&mut self, name: &str) -> bool {
        match self.devices.iter().position(|d| d.name == name) {
            Some(at) => {
                let changed = at != self.chosen;
                self.chosen = at;
                changed
            }
            None => false,
        }
    }
}

/// One row, as the AudioOutput and AudioInput components draw it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Row {
    /// Top of the row, given: the app puts its own gaps between rows.
    pub y: i32,
    pub title: String,
    /// Cut to the room the chip has, ending in ".." when it had to.
    pub value: String,
    /// `Kind` as a number; 0 draws no icon.
    pub icon: i32,
    /// Where the icon starts, from the chip's left edge.
    pub icon_x: i32,
    /// Where the name starts, from the chip's left edge.
    pub value_x: i32,
    /// Draws the chevrons.
    pub selected: bool,
}

/// Build a row on a chip `chip_w` wide. The icon and the name are centred together
/// in the whole chip, not in what the chevrons leave of it, so nothing moves as the
/// selector arrives and leaves. `empty` is what the row says before the devices
/// are known.
pub fn row_in(
    chip_w: i32,
    y: i32,
    title: &str,
    selector: &Selector,
    empty: &str,
    selected: bool,
) -> Row {
    let (label, kind) =
        selector.current().map_or((empty, Kind::Other), |d| (d.label.as_str(), d.kind));
    let arrows = if selected { tw("<") + tw(">") + metric::DROP_ARROW_PAD * 2 } else { 0 };
    let icon_w = kind.icon_w();
    let gap = if icon_w > 0 { metric::DEVICE_ICON_GAP } else { 0 };
    let value = fit(label, chip_w - metric::DROP_CHIP_INSET - arrows - icon_w - gap);
    let icon_x = (chip_w - (icon_w + gap + tw(&value))) / 2;
    Row {
        y,
        title: title.to_string(),
        icon: kind as i32,
        icon_x,
        value_x: icon_x + icon_w + gap,
        value,
        selected,
    }
}

pub fn row(y: i32, title: &str, selector: &Selector, empty: &str, selected: bool) -> Row {
    row_in(metric::DROP_CHIP_W, y, title, selector, empty, selected)
}
