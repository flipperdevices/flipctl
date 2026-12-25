//! The audio device rows, drawn: an output row and an input row on a panel-sized
//! page, laid out by `flipper_vmodel::audio` the way an app builds them.
//!
//! `AUDIO_RENDER=1` leaves each frame in `target/render` to look at.

use flipper_ui::pixel::Gray8;
use flipper_ui::slint_render::{render_frame, FlipperSlintPlatform};
use flipper_ui::theme::{self, PANEL_H, PANEL_W};
use flipper_vmodel::audio::{self, Kind, Selector};

include!(concat!(env!("OUT_DIR"), "/audio_rows.rs"));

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

fn shown(row: audio::Row) -> AudioRow {
    AudioRow {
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
fn states() -> Vec<(String, AudioRow, AudioRow)> {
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
    all
}

fn save(name: &str, frame: &[Gray8]) {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/render");
    std::fs::create_dir_all(&dir).expect("render dir");
    let file = std::fs::File::create(dir.join(format!("audio-{name}.png"))).expect("create png");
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
    let ui = AudioRows::new().expect("the component");
    ui.show().expect("show");
    let tokens: Vec<u8> = theme::ALL_COLORS.iter().map(|(_, _, r, ..)| *r).collect();
    for (name, output, input) in states() {
        ui.set_output(output);
        ui.set_input(input);
        window.request_redraw();
        let frame = render_frame(&window).expect("a frame");
        if std::env::var_os("AUDIO_RENDER").is_some() {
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
        (Kind::Speaker, "audio_speaker"),
        (Kind::Headphones, "audio_headphones"),
        (Kind::Hdmi, "audio_hdmi"),
        (Kind::DisplayPort, "audio_displayport"),
        (Kind::Mic, "audio_mic"),
        (Kind::Headset, "audio_headset"),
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
