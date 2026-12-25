//! Choosing where an app's sound goes and where it comes from.
//!
//! Two selectors, one for the outputs and one for the inputs, each a row the app
//! stacks with its other settings: Left and Right step through the devices, and
//! there is no list on OK. What the sound server lists comes in as `(name,
//! description)` pairs, from `flipctl_app::audio::watch` on a device and from a
//! test's own list here; nothing in this module asks the server anything.
//!
//! The panel's codec has one jack for headphones and headsets. Its speaker and its
//! headphones are one card's conflicting devices, so the sound server lists one sink
//! or the other: the headphones exactly while something is in the jack. That is the
//! only way to tell, and the codec's headset microphone, which is always listed, is
//! offered on the strength of it.

use flipper_gfx::font::ascii;

pub use crate::device::{row, row_in, Device, Kind, Row, Selector};

pub const SPEAKER: &str = "Speaker";
pub const HEADPHONES: &str = "Headphones";
pub const HDMI: &str = "HDMI";
pub const DISPLAYPORT: &str = "DisplayPort";
pub const MIC: &str = "Internal Microphone";
pub const HEADSET: &str = "Headset Microphone";

/// The sink flipctl pins an app to when it does not say: the codec's speaker.
pub const PINNED: &str = "alsa_output.platform-sound.HiFi__Speaker__sink";

/// The codec's other sinks and sources, named from the one flipctl pinned: the
/// headphones in the speaker's place, and the two microphones on the same card.
struct Codec {
    headphones: String,
    mic: String,
    headset: String,
}

impl Codec {
    fn of(pinned: &str) -> Option<Self> {
        if !pinned.ends_with("__Speaker__sink") {
            return None;
        }
        let input = pinned.replacen("alsa_output.", "alsa_input.", 1);
        Some(Self {
            headphones: pinned.replace("__Speaker__", "__Headphones__"),
            mic: input.replace("__Speaker__sink", "__Mic__source"),
            headset: input.replace("__Speaker__sink", "__Headset__source"),
        })
    }
}

/// Whether something is in the jack: the codec's headphones are listed.
pub fn jack_in(sinks: &[(String, String)], pinned: &str) -> bool {
    Codec::of(pinned).is_some_and(|c| sinks.iter().any(|(name, _)| *name == c.headphones))
}

/// A device that is not the codec's, by what its name says it is.
fn other(name: &str, description: &str) -> (usize, Device) {
    let lower = name.to_ascii_lowercase();
    let (rank, label, kind) = if lower.contains("hdmi") {
        (1, HDMI.to_string(), Kind::Hdmi)
    } else if lower.contains("-dp") || lower.contains("displayport") {
        (2, DISPLAYPORT.to_string(), Kind::DisplayPort)
    } else {
        (3, ascii(description), Kind::Other)
    };
    (rank, Device { name: name.to_string(), label, kind })
}

/// The panel first, then the rest in `rank` order and, within a rank, as listed.
fn ordered(first: Device, rest: Vec<(usize, Device)>) -> Vec<Device> {
    let mut rest = rest;
    rest.sort_by_key(|(rank, _)| *rank);
    std::iter::once(first).chain(rest.into_iter().map(|(_, d)| d)).collect()
}

/// The outputs: the panel first, as Headphones while the jack is in use and as the
/// pinned Speaker otherwise, then HDMI, DisplayPort and the rest under their own
/// descriptions. The speaker is offered even when it is not listed, since that is
/// where an app plays by default.
pub fn outputs(sinks: &[(String, String)], pinned: &str) -> Vec<Device> {
    let codec = Codec::of(pinned);
    let jack = jack_in(sinks, pinned);
    let panel = match &codec {
        Some(c) if jack => {
            Device { name: c.headphones.clone(), label: HEADPHONES.into(), kind: Kind::Headphones }
        }
        Some(_) => Device { name: pinned.to_string(), label: SPEAKER.into(), kind: Kind::Speaker },
        None => {
            let description =
                sinks.iter().find(|(n, _)| n == pinned).map_or(pinned, |(_, d)| d.as_str());
            other(pinned, description).1
        }
    };
    let rest = sinks
        .iter()
        .filter(|(name, _)| *name != pinned && codec.as_ref().is_none_or(|c| *name != c.headphones))
        .map(|(name, description)| other(name, description))
        .collect();
    ordered(panel, rest)
}

/// The inputs: the codec's internal microphone first, its headset microphone while
/// the jack is in use, then the rest under their own descriptions.
pub fn inputs(
    sources: &[(String, String)],
    sinks: &[(String, String)],
    pinned: &str,
) -> Vec<Device> {
    let Some(codec) = Codec::of(pinned) else {
        let mut all = sources.iter().map(|(n, d)| other(n, d)).collect::<Vec<_>>();
        all.sort_by_key(|(rank, _)| *rank);
        return all.into_iter().map(|(_, d)| d).collect();
    };
    let jack = jack_in(sinks, pinned);
    let mic = Device { name: codec.mic.clone(), label: MIC.into(), kind: Kind::Mic };
    let mut rest: Vec<(usize, Device)> = sources
        .iter()
        .filter(|(name, _)| {
            *name != codec.mic && *name != codec.headset && !name.ends_with(".monitor")
        })
        .map(|(name, description)| other(name, description))
        .collect();
    if jack {
        rest.push((
            0,
            Device { name: codec.headset.clone(), label: HEADSET.into(), kind: Kind::Headset },
        ));
    }
    ordered(mic, rest)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flipper_gfx::font::tw;
    use flipper_gfx::theme::metric;

    const PHONES: &str = "alsa_output.platform-sound.HiFi__Headphones__sink";
    const MIC_SRC: &str = "alsa_input.platform-sound.HiFi__Mic__source";
    const HEADSET_SRC: &str = "alsa_input.platform-sound.HiFi__Headset__source";

    fn listed(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs.iter().map(|(n, d)| (n.to_string(), d.to_string())).collect()
    }

    fn labels(devices: &[Device]) -> Vec<&str> {
        devices.iter().map(|d| d.label.as_str()).collect()
    }

    fn sinks(jack: bool) -> Vec<(String, String)> {
        let panel = if jack { PHONES } else { PINNED };
        listed(&[
            ("bluez_output.AA_BB.1", "WH-1000XM4"),
            ("alsa_output.platform-dp0-sound.HiFi__DP__sink", "DisplayPort Audio"),
            (panel, "NAU8822 Audio"),
            ("alsa_output.platform-hdmi-sound.HiFi__HDMI__sink", "HDMI Audio"),
        ])
    }

    fn sources() -> Vec<(String, String)> {
        listed(&[
            ("alsa_output.platform-sound.HiFi__Speaker__sink.monitor", "Monitor"),
            (HEADSET_SRC, "NAU8822 Audio Headset Microphone"),
            ("alsa_input.usb-Blue_Yeti", "Yeti Stereo Microphone"),
            (MIC_SRC, "NAU8822 Audio Internal Microphone"),
        ])
    }

    #[test]
    fn outputs_put_the_panel_first_and_name_the_rest() {
        assert_eq!(
            labels(&outputs(&sinks(false), PINNED)),
            [SPEAKER, HDMI, DISPLAYPORT, "WH-1000XM4"]
        );
        let plugged = outputs(&sinks(true), PINNED);
        assert_eq!(labels(&plugged), [HEADPHONES, HDMI, DISPLAYPORT, "WH-1000XM4"]);
        assert_eq!(plugged[0].name, PHONES);
        assert_eq!(plugged[0].kind, Kind::Headphones);
    }

    /// The speaker is where an app plays by default, so it is offered before the
    /// server has listed it.
    #[test]
    fn the_speaker_is_offered_even_unlisted() {
        assert_eq!(labels(&outputs(&[], PINNED)), [SPEAKER]);
    }

    #[test]
    fn the_headset_microphone_is_offered_only_while_the_jack_is_in_use() {
        assert_eq!(
            labels(&inputs(&sources(), &sinks(false), PINNED)),
            [MIC, "Yeti Stereo Microphone"]
        );
        let plugged = inputs(&sources(), &sinks(true), PINNED);
        assert_eq!(labels(&plugged), [MIC, HEADSET, "Yeti Stereo Microphone"]);
        assert_eq!((plugged[0].name.as_str(), plugged[1].name.as_str()), (MIC_SRC, HEADSET_SRC));
    }

    /// A plug swaps the panel's device, and a choice of it follows both ways; a
    /// choice of anything else stays put.
    #[test]
    fn a_choice_of_the_panel_follows_the_plug() {
        let mut out = Selector::new(outputs(&sinks(false), PINNED));
        assert!(out.update(outputs(&sinks(true), PINNED)));
        assert_eq!(out.current().unwrap().label, HEADPHONES);
        assert!(out.update(outputs(&sinks(false), PINNED)));
        assert_eq!(out.current().unwrap().label, SPEAKER);

        assert!(out.step(true));
        assert_eq!(out.current().unwrap().label, HDMI);
        assert!(!out.update(outputs(&sinks(true), PINNED)), "HDMI is still there");
        assert_eq!(out.current().unwrap().label, HDMI);
    }

    #[test]
    fn pulling_the_plug_takes_the_headset_microphone_away() {
        let mut input = Selector::new(inputs(&sources(), &sinks(true), PINNED));
        assert!(input.choose(HEADSET_SRC));
        assert!(input.update(inputs(&sources(), &sinks(false), PINNED)));
        assert_eq!(input.current().unwrap().label, MIC);
    }

    #[test]
    fn left_and_right_go_round_and_one_device_does_not_move() {
        let mut out = Selector::new(outputs(&sinks(false), PINNED));
        assert!(out.step(false));
        assert_eq!(out.current().unwrap().label, "WH-1000XM4");
        assert!(out.step(true));
        assert_eq!(out.current().unwrap().label, SPEAKER);
        let mut alone = Selector::new(outputs(&[], PINNED));
        assert!(!alone.step(true));
    }

    /// Icon and name are centred together, and the chevrons do not move them.
    #[test]
    fn the_icon_and_the_name_are_centred_together() {
        let out = Selector::new(outputs(&sinks(false), PINNED));
        let plain = row(0, "Output", &out, "", false);
        let chosen = row(0, "Output", &out, "", true);
        assert_eq!((plain.icon_x, plain.value_x), (chosen.icon_x, chosen.value_x));
        let w = Kind::Speaker.icon_w() + metric::DEVICE_ICON_GAP + tw(SPEAKER);
        assert_eq!(plain.icon_x, (metric::DROP_CHIP_W - w) / 2);
        assert_eq!(plain.value_x, plain.icon_x + Kind::Speaker.icon_w() + metric::DEVICE_ICON_GAP);
        assert_eq!(plain.icon, Kind::Speaker as i32);
    }

    /// The longest names fit the panel's chip whole, chevrons and icon included.
    #[test]
    fn the_names_fit_the_chip() {
        for (sinks_jack, label) in [(true, HEADSET), (false, MIC)] {
            let mut input = Selector::new(inputs(&sources(), &sinks(sinks_jack), PINNED));
            let name = input.devices().iter().find(|d| d.label == label).unwrap().name.clone();
            input.choose(&name);
            assert_eq!(row(0, "Input", &input, "", true).value, label);
        }
    }

    /// Before the server has answered the row says so, with no icon.
    #[test]
    fn an_empty_selector_says_what_it_is_given() {
        let r = row(0, "Output", &Selector::default(), "Updating...", false);
        assert_eq!((r.value.as_str(), r.icon), ("Updating...", 0));
    }

    /// A sink that is not the codec's speaker leaves no jack to read.
    #[test]
    fn another_pinned_sink_has_no_jack() {
        let hdmi = "alsa_output.platform-hdmi-sound.HiFi__HDMI__sink";
        assert!(!jack_in(&sinks(true), hdmi));
        assert_eq!(labels(&outputs(&sinks(true), hdmi))[..2], [HDMI, DISPLAYPORT]);
    }
}
