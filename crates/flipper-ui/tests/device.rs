//! The device rows, drawn: two rows on a panel-sized page, laid out by
//! `flipper_vmodel::device` the way an app builds them, for every device each of
//! `audio`, `storage` and `network` offers.
//!
//! `DEVICE_RENDER=1` leaves each frame in `target/render` to look at.

use flipper_data::bluetooth::BtDevice;
use flipper_data::iface::{Iface, IfaceKind};
use flipper_data::input::{InputDevice, InputKind};
use flipper_data::serial::{SerialKind, SerialPort};
use flipper_data::storage::{Bus, Disk, Part};
use flipper_ui::pixel::Gray8;
use flipper_ui::slint_render::{render_frame, FlipperSlintPlatform};
use flipper_ui::theme::{self, PANEL_H, PANEL_W};
use flipper_vmodel::audio::{self, Kind, Selector};
use flipper_vmodel::{bluetooth, input, network, serial, storage};

include!(concat!(env!("OUT_DIR"), "/device_rows.rs"));

const OUT_Y: i32 = 40;
const IN_Y: i32 = 55;

/// What the sound server lists, as `(name, description)` pairs.
type Pairs = Vec<(String, String)>;

fn listed(pairs: &[(&str, &str)]) -> Pairs {
    pairs.iter().map(|(n, d)| (n.to_string(), d.to_string())).collect()
}

/// What the sound server lists with headphones or a headset in the jack, or not.
fn server(jack: bool) -> (Pairs, Pairs) {
    let panel =
        if jack { "alsa_output.platform-sound.HiFi__Headphones__sink" } else { audio::PINNED };
    let sinks = listed(&[
        (panel, "NAU8822 Audio"),
        ("alsa_output.platform-hdmi-sound.HiFi__HDMI__sink", "HDMI Audio"),
        ("alsa_output.platform-dp0-sound.HiFi__DP__sink", "DisplayPort Audio"),
    ]);
    let sources = listed(&[
        ("alsa_input.platform-sound.HiFi__Mic__source", "NAU8822 Audio Internal Microphone"),
        ("alsa_input.platform-sound.HiFi__Headset__source", "NAU8822 Audio Headset Microphone"),
    ]);
    (sinks, sources)
}

fn shown(row: audio::Row) -> DeviceRow {
    DeviceRow {
        y: row.y as f32,
        title: row.title.as_str().into(),
        value: row.value.as_str().into(),
        icon: row.icon,
        icon_x: row.icon_x as f32,
        value_x: row.value_x as f32,
        selected: row.selected,
    }
}

/// Every state the rows are drawn in, by name: each output and each input, chosen
/// and with the selector on its row.
fn states() -> Vec<(String, DeviceRow, DeviceRow)> {
    let mut all = Vec::new();
    for jack in [false, true] {
        let (sinks, sources) = server(jack);
        let mut out = Selector::new(audio::outputs(&sinks, audio::PINNED));
        let mut input = Selector::new(audio::inputs(&sources, &sinks, audio::PINNED));
        for i in 0..out.devices().len().max(input.devices().len()) {
            let name = format!("{}-{i}", if jack { "jack" } else { "empty" });
            let on_output = i % 2 == 0;
            all.push((
                name,
                shown(audio::row(OUT_Y, "Output device", &out, "", on_output)),
                shown(audio::row(IN_Y, "Input device", &input, "", !on_output)),
            ));
            out.step(true);
            input.step(true);
        }
    }
    let mut disks = Selector::new(storage::devices(&disks(), std::path::Path::new("/home/user")));
    let mut nets = Selector::new(network::devices(&ifaces()));
    for i in 0..disks.devices().len().max(nets.devices().len()) {
        let on_disk = i % 2 == 0;
        all.push((
            format!("storage-network-{i}"),
            shown(audio::row(OUT_Y, "Storage", &disks, "", on_disk)),
            shown(audio::row(IN_Y, "Network", &nets, "", !on_disk)),
        ));
        disks.step(true);
        nets.step(true);
    }
    // Input and serial, then Bluetooth and input again, so every icon is drawn.
    let mut inputs = Selector::new(input::devices(&inputs(), input::Filter::default()));
    let mut ports = Selector::new(serial::devices(&ports()));
    let mut paired = Selector::new(bluetooth::devices(&paired(), |_| true));
    for i in 0..inputs.devices().len().max(ports.devices().len()).max(paired.devices().len()) {
        all.push((
            format!("input-serial-{i}"),
            shown(audio::row(OUT_Y, "Input", &inputs, "", true)),
            shown(audio::row(IN_Y, "Serial port", &ports, "", false)),
        ));
        all.push((
            format!("bluetooth-{i}"),
            shown(audio::row(OUT_Y, "Bluetooth", &paired, "", true)),
            shown(audio::row(IN_Y, "Serial port", &ports, "", false)),
        ));
        inputs.step(true);
        ports.step(true);
        paired.step(true);
    }
    all
}

fn inputs() -> Vec<InputDevice> {
    [
        ("Flipper Touchpad", InputKind::Touchpad, true),
        ("TrackPoint Keyboard II", InputKind::Keyboard, false),
        ("USB Mouse", InputKind::Mouse, false),
        ("Xbox Wireless Controller", InputKind::Gamepad, false),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (name, kind, internal))| InputDevice {
        path: format!("/dev/input/event{i}"),
        name: name.into(),
        kind,
        internal,
    })
    .collect()
}

fn ports() -> Vec<SerialPort> {
    vec![
        SerialPort {
            path: "/dev/ext_uart5".into(),
            kind: SerialKind::Header,
            name: "UART5".into(),
        },
        SerialPort {
            path: "/dev/ttyUSB0".into(),
            kind: SerialKind::Usb,
            name: "CP2102 USB to UART Bridge Controller".into(),
        },
    ]
}

fn paired() -> Vec<BtDevice> {
    [
        ("WH-1000XM4", "audio-headphones"),
        ("Pixel 8", "phone"),
        ("Thing", ""),
        ("K380", "input-keyboard"),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (name, icon))| BtDevice {
        address: format!("AA:{i}"),
        name: name.into(),
        icon: icon.into(),
        connected: i == 0,
    })
    .collect()
}

fn disks() -> Vec<Disk> {
    let disk = |name: &str, bus: Bus, free: Option<u64>| Disk {
        name: name.into(),
        bus,
        model: String::new(),
        link: String::new(),
        size: 64 << 30,
        parts: vec![Part {
            name: format!("{name}1"),
            size: 64 << 30,
            fs: "ext4".into(),
            label: String::new(),
            mounts: free.map(|_| "/".into()).into_iter().collect(),
            free,
        }],
    };
    vec![
        disk("sda", Bus::Ufs, Some(41 << 30)),
        disk("mmcblk0", Bus::Sd, Some(29 << 30)),
        disk("sde", Bus::Usb, Some(12 << 30)),
    ]
}

fn ifaces() -> Vec<Iface> {
    [
        ("end0", IfaceKind::Ethernet),
        ("wlan0", IfaceKind::Wifi),
        ("wwan0", IfaceKind::Modem),
        ("usb0", IfaceKind::Usb),
    ]
    .into_iter()
    .map(|(name, kind)| Iface { name: name.into(), kind, carrier: true })
    .collect()
}

fn save(name: &str, frame: &[Gray8]) {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/render");
    std::fs::create_dir_all(&dir).expect("render dir");
    let file = std::fs::File::create(dir.join(format!("device-{name}.png"))).expect("create png");
    let mut encoder =
        png::Encoder::new(std::io::BufWriter::new(file), u32::from(PANEL_W), u32::from(PANEL_H));
    encoder.set_color(png::ColorType::Grayscale);
    encoder.set_depth(png::BitDepth::Eight);
    let data: Vec<u8> = frame.iter().map(|p| p.0).collect();
    encoder.write_header().expect("png header").write_image_data(&data).expect("png data");
}

/// Invariant 1: every pixel is a token's grey. The icons are 1-bit black on
/// nothing, so they need no exemption.
#[test]
fn the_rows_draw_in_tokens() {
    let window = FlipperSlintPlatform::install_sized(u32::from(PANEL_W), u32::from(PANEL_H));
    let ui = DeviceRows::new().expect("the component");
    ui.show().expect("show");
    let tokens: Vec<u8> = theme::ALL_COLORS.iter().map(|(_, _, r, ..)| *r).collect();
    for (name, output, input) in states() {
        ui.set_output(output);
        ui.set_input(input);
        window.request_redraw();
        let frame = render_frame(&window).expect("a frame");
        if std::env::var_os("DEVICE_RENDER").is_some() {
            save(&name, &frame);
        }
        let stride = usize::from(PANEL_W);
        let off: Vec<String> = frame
            .iter()
            .enumerate()
            .filter(|(_, px)| !tokens.contains(&px.0))
            .take(8)
            .map(|(i, px)| format!("({}, {}) = {}", i % stride, i / stride, px.0))
            .collect();
        assert!(off.is_empty(), "{name}: off-palette pixels {off:?}");
    }
}

/// The widths the layout leaves for the icons are the sprites' own.
#[test]
fn the_icons_are_as_wide_as_the_layout_says() {
    let icons = [
        (Kind::Speaker, "device_speaker"),
        (Kind::Headphones, "device_headphones"),
        (Kind::Hdmi, "device_hdmi"),
        (Kind::DisplayPort, "device_displayport"),
        (Kind::Mic, "device_mic"),
        (Kind::Headset, "device_headset"),
        (Kind::Internal, "device_internal"),
        (Kind::SdCard, "device_sdcard"),
        (Kind::UsbDrive, "device_usbdrive"),
        (Kind::Wifi, "device_wifi"),
        (Kind::Ethernet, "device_ethernet"),
        (Kind::Modem, "device_modem"),
        (Kind::UsbNet, "device_usbnet"),
        (Kind::Keyboard, "device_keyboard"),
        (Kind::Mouse, "device_mouse"),
        (Kind::Touchpad, "device_touchpad"),
        (Kind::Gamepad, "device_gamepad"),
        (Kind::Bluetooth, "device_bluetooth"),
        (Kind::Phone, "device_phone"),
        (Kind::HeaderUart, "device_header_uart"),
        (Kind::UsbSerial, "device_usb_serial"),
    ];
    for (kind, file) in icons {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("assets/icons")
            .join(format!("{file}.png"));
        let decoder = png::Decoder::new(std::fs::File::open(&path).expect("open icon"));
        let info = decoder.read_info().expect("png info");
        let (w, h) = (info.info().width as i32, info.info().height as i32);
        assert_eq!(w, kind.icon_w(), "{file}");
        assert!(h <= theme::metric::DROP_CHIP_H, "{file} is taller than the chip");
    }
}
