//! The Ethernet page: a card per link, and a dump of the one that is open.

use super::*;

/// One Ethernet card. Copied into ethernet.slint's `EthLink`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EthLink {
    pub name: String,
    pub connected: bool,
    pub ipv4: String,
    pub ipv6: String,
    pub speed: String,
    pub rx: String,
    pub tx: String,
    pub method: String,
}

/// One row of an interface's dump. Kinds are documented on ethernet.slint's
/// `EthDetailRow`, which this is copied into.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EthDetailRow {
    pub kind: i32,
    /// This row's y within the content, the sum of the heights above it.
    pub top: f32,
    pub label: String,
    pub value: String,
    pub speed: String,
    pub rx: String,
    pub tx: String,
}

/// The Ethernet page's cards, formatted the way the prototype's tab expects
/// them: already-rendered strings, so the component does no arithmetic.
pub fn eth_links(ifaces: &[flipper_data::sysinfo::Iface]) -> Vec<EthLink> {
    ifaces
        .iter()
        .map(|i| EthLink {
            name: sysinfo::iface_display_name(&i.name).as_str().into(),
            connected: i.connected,
            ipv4: i.ipv4.first().map_or("", |s| s.as_str()).into(),
            ipv6: i.ipv6.first().map_or("", |s| s.as_str()).into(),
            speed: format_speed(i.speed).as_str().into(),
            rx: if i.connected { sysinfo::format_bytes(i.rx_bytes) } else { String::new() }
                .as_str()
                .into(),
            tx: if i.connected { sysinfo::format_bytes(i.tx_bytes) } else { String::new() }
                .as_str()
                .into(),
            method: format_method(&i.method).as_str().into(),
        })
        .collect()
}

/// One row of the dump. Kinds are documented on EthDetailRow.
fn drow(kind: i32, label: &str, value: &str) -> EthDetailRow {
    EthDetailRow {
        kind,
        top: 0.0,
        label: label.into(),
        value: value.into(),
        speed: "".into(),
        rx: "".into(),
        tx: "".into(),
    }
}

/// A section: written inline when it has one entry, as a header plus indented
/// entries when it has more. The single-entry case is the common one for an
/// address, and inlining it avoids a tabulation break for nothing.
fn push_list(out: &mut Vec<EthDetailRow>, label: &str, items: &[String]) {
    match items {
        [] => {}
        [only] => out.push(drow(2, label, only)),
        many => {
            out.push(drow(3, label, ""));
            out.extend(many.iter().map(|item| drow(4, "", item)));
        }
    }
}

/// The verbose dump for one interface, from `buildDetailRows`.
///
/// Section order is the prototype's: identity, link stats, addressing method,
/// IPv4, IPv6, DNS, each behind a rule and each omitted when it has nothing to
/// say.
///
/// Returns the rows with their own y already filled in, and the total height:
/// the renderer cannot accumulate across a loop, and the caller needs the total
/// for the scroll limit anyway.
pub fn eth_detail(iface: &sysinfo::Iface) -> (Vec<EthDetailRow>, f32) {
    use flipper_gfx::theme::metric::{ETH_MODAL_DIVIDER_H, ETH_MODAL_LINE_H};

    let mut out = Vec::new();
    // The prototype cleans NetworkManager's state string; sysfs gives the plain
    // word already.
    let state = if iface.connected { "Connected" } else { "Disconnected" };
    out.push(drow(0, &format!("{}  {}", sysinfo::iface_display_name(&iface.name), state), ""));

    let speed = format_speed(iface.speed);
    if !speed.is_empty() || iface.rx_bytes > 0 || iface.tx_bytes > 0 {
        out.push(drow(1, "", ""));
        out.push(EthDetailRow {
            speed: speed.as_str().into(),
            rx: sysinfo::format_bytes(iface.rx_bytes).as_str().into(),
            tx: sysinfo::format_bytes(iface.tx_bytes).as_str().into(),
            ..drow(5, "", "")
        });
    }

    let method = format_method(&iface.method);
    if !method.is_empty() {
        out.push(drow(1, "", ""));
        out.push(drow(2, "Method:", &method));
    }

    if !iface.ipv4.is_empty() || !iface.gateway.is_empty() {
        out.push(drow(1, "", ""));
        push_list(&mut out, "IPv4:", &iface.ipv4);
        if !iface.gateway.is_empty() {
            out.push(drow(2, "Gateway4:", &iface.gateway));
        }
    }
    if !iface.ipv6.is_empty() {
        out.push(drow(1, "", ""));
        push_list(&mut out, "IPv6:", &iface.ipv6);
    }
    if !iface.dns.is_empty() {
        out.push(drow(1, "", ""));
        push_list(&mut out, "DNS:", &iface.dns);
    }

    let mut top = 0.0f32;
    for row in &mut out {
        row.top = top;
        top += if row.kind == 1 { ETH_MODAL_DIVIDER_H as f32 } else { ETH_MODAL_LINE_H as f32 };
    }
    (out, top)
}
