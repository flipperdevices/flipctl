//! What the USB-C power popup asks: charge the Flipper, or power the partner with
//! one of the port's capability sets.

use crate::popup::Choice;
use flipper_data::usb_pd::{Pick, Port, Set, SUSTAINED_MW};

/// Charging the Flipper, then giving power with each set.
pub fn choice(port: &Port) -> Choice {
    let sets = &port.sets;
    Choice {
        title: "USB-C1 power".into(),
        options: std::iter::once("Charge the Flipper".into())
            .chain(sets.iter().map(|s| format!("Power out {}", label(s))))
            .collect(),
        notes: std::iter::once(String::new()).chain(sets.iter().map(|s| mode(s).into())).collect(),
        hints: std::iter::once(Vec::new())
            .chain(sets.iter().map(|s| hint(s).into_iter().map(String::from).collect()))
            .collect(),
        selected: if port.powering() { 1 + port.selected } else { 0 },
    }
}

/// What option `at` of `choice()` asks for.
pub fn pick(port: &Port, at: usize) -> Option<Pick> {
    match at {
        0 => Some(Pick::Charge),
        _ => port.sets.get(at - 1).map(|s| Pick::Out(s.name.clone())),
    }
}

/// The option as the popup lists it. One supply says its volts and amps; a
/// range of them says its volts, since the current differs at each, and both
/// say the most power the set delivers.
pub fn label(set: &Set) -> String {
    let Some(best) = set.best() else {
        return set.name.clone();
    };
    let watts = decimal(best.mw());
    let low = set.pdos.iter().map(|p| p.mv).min().unwrap_or(best.mv);
    let high = set.pdos.iter().map(|p| p.mv).max().unwrap_or(best.mv);
    if low == high {
        format!("{}V {}A ({watts}W)", decimal(best.mv), decimal(best.ma))
    } else {
        format!("{}-{}V ({watts}W)", decimal(low), decimal(high))
    }
}

/// What the settings row shows for it.
pub fn short(set: &Set) -> String {
    match set.best() {
        Some(_) if set.five_volt_only() => "5V".into(),
        Some(best) => format!("{}W", decimal(best.mw())),
        None => set.name.clone(),
    }
}

/// What the set is for, beside it in the list.
pub fn mode(set: &Set) -> &'static str {
    match set.best() {
        None => "",
        Some(_) if set.five_volt_only() => "Compatibility",
        Some(best) if best.mw() > SUSTAINED_MW => "Burst only",
        Some(_) => "Normal",
    }
}

/// The lines under the list while this set is the one picked: a warning for
/// one the battery cannot keep up.
pub fn hint(set: &Set) -> Vec<&'static str> {
    match set.best() {
        Some(best) if best.mw() > SUSTAINED_MW => {
            vec!["CAUTION: the device will overheat quickly"]
        }
        _ => Vec::new(),
    }
}

/// A count of thousandths, as the shortest decimal: 1350 is "1.35", 3000 is "3".
fn decimal(milli: u32) -> String {
    let text = format!("{}.{:03}", milli / 1000, milli % 1000);
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use flipper_data::usb_pd::{Partner, Pdo, Role};

    /// The Flipper's three sets, as its device tree gives them.
    fn port(role: Role, partner: Option<Partner>) -> Port {
        let set = |name: &str, pdos: &[(u32, u32)]| Set {
            name: name.into(),
            pdos: pdos.iter().map(|&(mv, ma)| Pdo { mv, ma }).collect(),
        };
        Port {
            path: "port0".into(),
            sets: vec![
                set("pd0", &[(5000, 3000)]),
                set(
                    "pd1",
                    &[(5000, 3000), (9000, 2000), (12000, 1500), (15000, 1100), (20000, 750)],
                ),
                set(
                    "pd2",
                    &[(5000, 3000), (9000, 3000), (12000, 2250), (15000, 1800), (20000, 1350)],
                ),
            ],
            selected: 0,
            role,
            partner,
        }
    }

    /// Charging comes first, and the selector starts on what the port is doing.
    #[test]
    fn the_choice_is_charging_or_a_set() {
        let read = port(Role::Sink, None);
        let c = choice(&read);
        assert_eq!(
            c.options,
            [
                "Charge the Flipper",
                "Power out 5V 3A (15W)",
                "Power out 5-20V (18W)",
                "Power out 5-20V (27W)"
            ]
        );
        assert_eq!(c.notes, ["", "Compatibility", "Normal", "Burst only"]);
        assert_eq!(c.hints[3], ["CAUTION: the device will overheat quickly"]);
        assert_eq!(c.selected, 0);
        assert_eq!(pick(&read, 0), Some(Pick::Charge));
        assert_eq!(pick(&read, 2), Some(Pick::Out("pd1".into())));
        assert_eq!(pick(&read, 4), None);

        let short: Vec<String> = read.sets.iter().map(short).collect();
        assert_eq!(short, ["5V", "18W", "27W"]);

        let powering = port(Role::Source, Some(Partner { pd: true }));
        assert_eq!(choice(&powering).selected, 1);
    }
}
