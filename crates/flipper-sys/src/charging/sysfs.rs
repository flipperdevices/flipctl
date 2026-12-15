// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 Flipper FZCO

//! The charger, the port and the source, as sysfs has them.

use std::fs;
use std::path::{Path, PathBuf};

use super::policy::{Apdo, Pdo, Sample};
use crate::usb_pd::{self, read, Role, Supply};

const POWER_SUPPLY: &str = "/sys/class/power_supply";
const HWMON: &str = "/sys/class/hwmon";
const CHARGER: &str = "bq257xx-charger";
const TCPM_PREFIX: &str = "tcpm-source-psy-";
/// DT node name of the charger's ADC in hwmon.
const ADC_NODE: &str = "iio-hwmon";

fn num(path: &Path) -> Option<i64> {
    read(path)?.parse().ok()
}

/// The files a sample comes from.
#[derive(Clone, Debug)]
pub struct Sensors {
    charger: PathBuf,
    vbus: PathBuf,
    ibus: PathBuf,
}

fn hwmons() -> Vec<PathBuf> {
    fs::read_dir(HWMON).map(|d| d.flatten().map(|e| e.path()).collect()).unwrap_or_default()
}

fn of_node_name(hwmon: &Path) -> Option<String> {
    read(&hwmon.join("device/of_node/name"))
}

/// `kind` channel of `hwmon` labelled `label`, as its `_input` file.
fn labelled(hwmon: &Path, kind: &str, label: &str) -> Option<PathBuf> {
    fs::read_dir(hwmon).ok()?.flatten().find_map(|e| {
        let name = e.file_name().into_string().ok()?;
        let channel = name.strip_suffix("_label")?;
        (channel.starts_with(kind) && read(&e.path())? == label)
            .then(|| hwmon.join(format!("{channel}_input")))
    })
}

impl Sensors {
    pub fn find() -> Option<Self> {
        let charger = Path::new(POWER_SUPPLY).join(CHARGER);
        if !charger.is_dir() {
            return None;
        }
        let adc = hwmons().into_iter().find(|h| of_node_name(h).as_deref() == Some(ADC_NODE))?;
        Some(Self {
            vbus: labelled(&adc, "in", "vbus")?,
            ibus: labelled(&adc, "curr", "ibus")?,
            charger,
        })
    }

    pub fn sample(&self, source_ma: i32) -> Option<Sample> {
        let c = |p: &str| num(&self.charger.join(p));
        Some(Sample {
            vbus_mv: num(&self.vbus)? as i32,
            ibus_ma: num(&self.ibus)? as i32,
            vbat_mv: (c("voltage_now")? / 1000) as i32,
            iindpm: c("input_current_regulation_active")? != 0,
            vindpm: c("input_voltage_regulation_active")? != 0,
            source_ma,
            charger_limit_ma: c("input_current_limit").map_or(0, |ua| (ua / 1000) as i32),
        })
    }
}

/// A capability set the port can offer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Set {
    pub name: String,
    /// The highest voltage it accepts as a sink.
    pub sink_max_mv: i32,
}

/// What the source offers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Offer {
    pub fixed: Vec<Pdo>,
    pub pps: Vec<Apdo>,
}

impl Offer {
    fn read(dir: &Path) -> Self {
        let mut offer = Self::default();
        for supply in usb_pd::supplies(dir) {
            match supply {
                Supply::Fixed { mv, ma } => offer.fixed.push(Pdo { mv: mv as i32, ma: ma as i32 }),
                Supply::Programmable { min_mv, max_mv, ma } => offer.pps.push(Apdo {
                    min_mv: min_mv as i32,
                    max_mv: max_mv as i32,
                    max_ma: ma as i32,
                }),
                Supply::Variable { .. } => {}
            }
        }
        offer
    }

    /// The highest voltage any APDO reaches, or None without PPS.
    pub fn pps_max_mv(&self) -> Option<i32> {
        self.pps.iter().map(|a| a.max_mv).max()
    }

    /// The fixed supply a contract at `mv` is on.
    pub fn fixed_at(&self, mv: i32) -> Option<Pdo> {
        self.fixed.iter().copied().find(|p| (p.mv - mv).abs() <= p.mv / 20)
    }
}

/// The contract with the source, as TCPM reports it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Contract {
    /// 0 offline, 1 fixed, 2 programmable.
    pub online: u8,
    pub mv: i32,
    /// The operating current, and the most the supply allows.
    pub ma: i32,
    pub max_ma: i32,
}

impl Contract {
    /// Matches something the source offers: anything else is a value left
    /// over from before the negotiation finished.
    pub fn settled(&self, offer: &Offer) -> bool {
        match self.online {
            2 => offer.pps.iter().any(|a| (a.min_mv..=a.max_mv).contains(&self.mv)),
            1 => offer.fixed_at(self.mv).is_some(),
            _ => false,
        }
    }
}

/// The port and whatever is plugged into it.
#[derive(Clone, Debug)]
pub struct Port {
    pub sink: bool,
    pub pd_partner: bool,
    pub sets: Vec<Set>,
    pub selected: usize,
    pub contract: Contract,
    pub offer: Offer,
}

#[derive(Clone, Debug)]
pub struct Paths {
    pub port: PathBuf,
    pub partner: PathBuf,
    pub tcpm: PathBuf,
}

impl Paths {
    pub fn find() -> Option<Self> {
        let tcpm = fs::read_dir(POWER_SUPPLY)
            .ok()?
            .flatten()
            .find(|e| e.file_name().to_string_lossy().starts_with(TCPM_PREFIX))?
            .path();
        let (port, partner) = usb_pd::find_port()?;
        Some(Self { port, partner, tcpm })
    }

    pub fn read_port(&self) -> Option<Port> {
        let state = usb_pd::read_state(&self.port, &self.partner, Path::new(usb_pd::SETS))?;
        let pd_partner = state.partner.is_some_and(|p| p.pd);
        let t = |p: &str| num(&self.tcpm.join(p)).unwrap_or(0);
        Some(Port {
            sink: state.role == Role::Sink,
            pd_partner,
            sets: state
                .sets
                .into_iter()
                .map(|(name, sink_max_mv)| Set { name, sink_max_mv })
                .collect(),
            selected: state.selected,
            contract: Contract {
                online: t("online") as u8,
                mv: (t("voltage_now") / 1000) as i32,
                ma: (t("current_now") / 1000) as i32,
                max_ma: (t("current_max") / 1000) as i32,
            },
            offer: if pd_partner {
                Offer::read(&self.partner.join("usb_power_delivery/source-capabilities"))
            } else {
                Offer::default()
            },
        })
    }

    pub fn tcpm(&self, attr: &str) -> PathBuf {
        self.tcpm.join(attr)
    }

    pub fn select(&self) -> PathBuf {
        self.port.join("select_usb_power_delivery")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("charging-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn put(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, format!("{text}\n")).unwrap();
    }

    #[test]
    fn the_offer_splits_fixed_and_programmable_supplies() {
        let dir = scratch("offer");
        put(&dir.join("1:fixed_supply/voltage"), "5000mV");
        put(&dir.join("1:fixed_supply/maximum_current"), "3000mA");
        put(&dir.join("2:fixed_supply/voltage"), "9000mV");
        put(&dir.join("2:fixed_supply/maximum_current"), "3000mA");
        put(&dir.join("3:programmable_supply/minimum_voltage"), "3300mV");
        put(&dir.join("3:programmable_supply/maximum_voltage"), "11000mV");
        put(&dir.join("3:programmable_supply/maximum_current"), "5000mA");
        put(&dir.join("4:programmable_supply/minimum_voltage"), "3300mV");
        put(&dir.join("4:programmable_supply/maximum_voltage"), "21000mV");
        put(&dir.join("4:programmable_supply/maximum_current"), "3000mA");
        let o = Offer::read(&dir);
        assert_eq!(o.fixed, [Pdo { mv: 5000, ma: 3000 }, Pdo { mv: 9000, ma: 3000 }]);
        assert_eq!(o.pps.len(), 2);
        assert_eq!(o.pps_max_mv(), Some(21000));
        assert_eq!(o.fixed_at(9000), Some(Pdo { mv: 9000, ma: 3000 }));
        assert_eq!(o.fixed_at(12000), None);
    }

    #[test]
    fn a_contract_settles_on_something_offered() {
        let offer = Offer {
            fixed: vec![Pdo { mv: 5000, ma: 3000 }, Pdo { mv: 9000, ma: 3000 }],
            pps: vec![Apdo { min_mv: 3300, max_mv: 11000, max_ma: 5000 }],
        };
        let c = |online, mv| Contract { online, mv, ..Default::default() };
        assert!(c(1, 9000).settled(&offer));
        assert!(!c(1, 20000).settled(&offer));
        assert!(c(2, 8720).settled(&offer));
        assert!(!c(2, 20000).settled(&offer));
        assert!(!c(0, 5000).settled(&offer));
    }

    #[test]
    fn device_tree_names_lose_their_nul() {
        let dir = scratch("of-node");
        fs::create_dir_all(dir.join("device/of_node")).unwrap();
        fs::write(dir.join("device/of_node/name"), "iio-hwmon\0").unwrap();
        assert_eq!(of_node_name(&dir).as_deref(), Some("iio-hwmon"));
    }

    #[test]
    fn hwmon_channels_are_found_by_label() {
        let dir = scratch("hwmon");
        put(&dir.join("in0_label"), "vbus");
        put(&dir.join("in1_label"), "vsys");
        put(&dir.join("curr1_label"), "ibus");
        assert_eq!(labelled(&dir, "in", "vsys"), Some(dir.join("in1_input")));
        assert_eq!(labelled(&dir, "curr", "ibus"), Some(dir.join("curr1_input")));
        assert_eq!(labelled(&dir, "in", "ibus"), None);
    }
}
