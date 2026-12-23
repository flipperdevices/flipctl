//! No two pieces of text on a screen run into each other, or into an icon or a
//! selector's chevron bar.
//!
//! Each screen is filled through its own view model with the longest text it is
//! likely to be given, bound by the shell's own code, and every visible `Text` is
//! read back from the element tree, its box where Slint laid it out. An empty string
//! lays out zero wide and is passed over. Two boxes that cross are two strings drawn
//! over each other: a long label running into its value is the case that got
//! through, on Update Flipper OS. A saved network's name running under the
//! selector's bar was another.

use flipper_host::app::AppEntry;
use flipper_host::catalogue;
use flipper_sys::boot::{Entry, Kernels, Listing, Profile};
use flipper_sys::sysinfo;
use flipper_sys::wifi::{Details, Family, Network, Saved, Scan};
use flipper_ui::theme::metric;
use flipper_ui::ui::{Root, Screen};
use flipper_ui::{FlipperKey, KeyEvent};
use flipper_vmodel::boot_menu::{Answer, AutoStart, BootMenu};
use flipper_vmodel::detail::{Disks, Live, Reading};
use flipper_vmodel::menu::Detail;
use flipper_vmodel::wifi_page::{Detail as WifiDetail, List, Modal};
use i_slint_backend_testing::ElementQuery;
use slint::ComponentHandle;

use super::Run;
use crate::panel::Shell;

/// A visible string's box, x, y, right and bottom, and its element's name when
/// it has one. The search API does not hand out the string itself.
struct Placed {
    name: String,
    at: (f32, f32, f32, f32),
}

/// The overlays, each in the tree only while it is open. Each is opaque, so text
/// of the screen under it is covered rather than crossed.
const COVERS: [&str; 5] = ["BootPopup", "Modal", "ChoicePopup", "WifiListModal", "WifiDetailModal"];

fn placed(texts: Vec<i_slint_backend_testing::ElementHandle>) -> Vec<Placed> {
    texts
        .into_iter()
        .filter_map(|e| {
            let (p, s) = (e.absolute_position(), e.size());
            let name =
                e.id().filter(|id| !id.is_empty()).map_or("Text".into(), |id| id.to_string());
            (s.width > 0.0 && s.height > 0.0)
                .then_some(Placed { name, at: (p.x, p.y, p.x + s.width, p.y + s.height) })
        })
        .collect()
}

fn meets(a: (f32, f32, f32, f32), b: (f32, f32, f32, f32)) -> bool {
    a.0 < b.2 && b.0 < a.2 && a.1 < b.3 && b.1 < a.3
}

/// What can be seen of one element type, less what an open overlay covers.
fn seen(screen: &Root, kind: &str) -> Vec<Placed> {
    let mut all = placed(ElementQuery::from_root(screen).match_type_name(kind).find_all());
    for cover in COVERS {
        for overlay in ElementQuery::from_root(screen).match_type_name(cover).find_all() {
            let (p, s) = (overlay.absolute_position(), overlay.size());
            let over = (p.x, p.y, p.x + s.width, p.y + s.height);
            let own = placed(overlay.query_descendants().match_type_name(kind).find_all());
            all.retain(|t| !meets(t.at, over) || own.iter().any(|o| o.at == t.at));
        }
    }
    all
}

/// What text must keep clear of besides other text: the icons, and the chevron
/// bar on a selector's right edge, less the ">" drawn in it.
fn obstacles(screen: &Root) -> (Vec<Placed>, Vec<Placed>) {
    let own = ElementQuery::from_root(screen)
        .match_type_name("CardChevron")
        .find_all()
        .into_iter()
        .flat_map(|bar| placed(bar.query_descendants().match_type_name("Text").find_all()))
        .collect();
    let bars = seen(screen, "CardChevron");
    let mut walls = seen(screen, "Image");
    walls.extend(bars.into_iter().map(|b| Placed {
        name: "chevron bar".into(),
        at: (b.at.2 - metric::CARD_CHEVRON_W as f32, b.at.1, b.at.2, b.at.3),
    }));
    (walls, own)
}

/// Whether two boxes cross. Slint measures a string a pixel wider than its ink,
/// so boxes that share only that column are let be. A box is the face's whole
/// line, taller than the 12px rows are apart, so rows above and below one another
/// always share a few pixels: only boxes that share half their height, things on
/// one line, count.
fn cross(a: &Placed, b: &Placed) -> bool {
    let across = a.at.2.min(b.at.2) - a.at.0.max(b.at.0);
    let down = a.at.3.min(b.at.3) - a.at.1.max(b.at.1);
    let shorter = (a.at.3 - a.at.1).min(b.at.3 - b.at.1);
    across > 1.0 && down >= shorter / 2.0
}

/// The pairs that cross: text and text, and text and an obstacle.
fn crossings(screen: &Root) -> Vec<String> {
    let texts = seen(screen, "Text");
    let (walls, own) = obstacles(screen);
    let mut out = Vec::new();
    let mut found = |a: &Placed, b: &Placed| {
        if cross(a, b) {
            out.push(format!("{} at {:?} crosses {} at {:?}", a.name, a.at, b.name, b.at));
        }
    };
    for (i, a) in texts.iter().enumerate() {
        for b in &texts[i + 1..] {
            found(a, b);
        }
        if own.iter().all(|o| o.at != a.at) {
            for w in &walls {
                found(a, w);
            }
        }
    }
    out
}

/// Shots taken so far, to number them in the order they were checked.
static SHOTS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Lay the screen out and look for crossings. With `FLIPCTL_SHOTS` naming a folder,
/// each frame checked is saved there too, so what was checked can be looked at.
fn check(s: &Shell, what: &str, failures: &mut Vec<String>) {
    let screen = &s.screen;
    screen.show().expect("show");
    slint::platform::update_timers_and_animations();
    if let Some(dir) = std::env::var_os("FLIPCTL_SHOTS") {
        let n = SHOTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let name: String =
            what.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
        let path = std::path::Path::new(&dir).join(format!("{n:03}-{name}.png"));
        crate::png::write_frame(&s.window, &path.to_string_lossy()).expect("a shot");
    }
    failures.extend(crossings(screen).into_iter().map(|c| format!("{what}: {c}")));
}

fn press(key: FlipperKey) -> KeyEvent {
    KeyEvent { key, down: true }
}

/// The open detail page, scrolled through: a row below the fold is not laid out.
fn detail_page(run: &mut Run, what: &str, failures: &mut Vec<String>) {
    let s = &mut run.shell;
    s.show_detail();
    let rows = s.detail_page.live.as_ref().expect("opened").rows(&s.detail_page.applying).len();
    for offset in 0..rows.max(1) as i32 {
        s.detail_page.offset = offset;
        s.detail_page.dirty = true;
        s.bind_detail();
        check(s, &format!("{what}, from row {offset}"), failures);
    }
}

fn open_detail(run: &mut Run, which: Detail, readings: Vec<Reading>) {
    let page = &mut run.shell.detail_page;
    page.open(Live::open(which));
    for reading in readings {
        page.feed(reading);
    }
}

fn system() -> sysinfo::System {
    sysinfo::System {
        model: "Flipper One F0B1C2 with a long model string".into(),
        hostname: "flipperone-45d248-with-a-long-name".into(),
        soc: "Rockchip RK3576".into(),
        cpu: "4x Cortex-A72 @ 2.2 GHz + 4x Cortex-A53 @ 1.8 GHz".into(),
        serial: "45d24845d24845d2".into(),
        mem_used: 3_456_789_012,
        mem_total: 8_589_934_592,
        os: "Flipper OS 1.0 (Debian GNU/Linux 13 trixie)".into(),
        profile: "@Desktop-Computer__Work-and-Play__".into(),
        build: "1634".into(),
        installed: "2026-12-22 10:11".into(),
        kernel: "Linux 6.19.0-rc5-flipper-mainline-00042-gdeadbeef".into(),
        radios: vec![("Wi-Fi".into(), "MediaTek mt7921u on USB 2 port 4".into())],
        macs: vec![("Ethernet end0".into(), "e2:ae:90:31:ac:d9".into())],
        uptime: "12 days, 3 hours, 45 minutes".into(),
        ..Default::default()
    }
}

fn routes() -> Vec<sysinfo::Route> {
    vec![
        sysinfo::Route {
            family: "IPv4",
            gateway: "192.168.100.254".into(),
            dev: "wlxb06b11673c1a".into(),
            metric: Some(20600),
        },
        sysinfo::Route {
            family: "IPv6",
            gateway: "fe80::1234:5678:9abc:def0".into(),
            dev: "enx001122334455".into(),
            metric: Some(1024),
        },
    ]
}

fn battery() -> sysinfo::Battery {
    sysinfo::Battery {
        available: true,
        status: "Not charging".into(),
        capacity: Some(100),
        voltage: Some(16.789),
        current: Some(-12.345),
        power: Some(-123.456),
        charge_now: Some(10.123),
        charge_full: Some(10.456),
        time_to_empty: Some(359_999),
        time_to_full: Some(359_999),
        temp: Some(-123),
    }
}

fn disks() -> Disks {
    let disk = |device: &str| sysinfo::Disk {
        device: device.into(),
        mounted: true,
        used_gb: 1234.5,
        total_gb: 2048.0,
    };
    Disks { internal: disk("/dev/sda1"), internal_kind: "eMMC", sd: disk("/dev/mmcblk1p1") }
}

/// Networks named as long as an SSID may be, saved and in range.
fn wifi(run: &mut Run, failures: &mut Vec<String>) {
    let long = "Flipper Lab Guest Network 5G-2";
    let networks = vec![
        Network { ssid: long.into(), signal: 88, security: "WPA2 WPA3".into() },
        Network { ssid: "x".repeat(32), signal: 20, security: "WPA1 WPA2 802.1X".into() },
    ];
    let saved = vec![Saved {
        name: long.into(),
        ssid: long.into(),
        security: "wpa-psk".into(),
        autoconnect: true,
        last_connected: 1_766_400_000,
    }];
    let s = &mut run.shell;
    s.net_now = flipper_sys::net::Net {
        wifi_enabled: true,
        wifi_connected: true,
        ssid: long.into(),
        ..Default::default()
    };
    s.wifi_page.open();
    s.wifi_page.feed(Scan { ready: true, networks }, Some(saved));
    s.router.show(&s.screen, Screen::Wifi);
    for (what, modal) in [
        ("Wi-Fi", Modal::None),
        ("Wi-Fi, networks in range", Modal::Visible(List::default())),
        ("Wi-Fi, saved networks", Modal::Saved(List::default())),
    ] {
        s.wifi_page.modal = modal;
        crate::wifi::bind(&s.screen, &s.wifi_page.view(&s.net_now, false));
        check(s, what, failures);
    }

    // One profile's settings, every field as long as it gets.
    let family = Family {
        method: "manual".into(),
        gateway: "fe80::1234:5678:9abc:def0".into(),
        dns: "2001:4860:4860::8888, 2001:4860:4860::8844".into(),
        addresses: vec!["2001:db8:85a3::8a2e:370:7334/64".into()],
    };
    let details = Details {
        name: long.into(),
        autoconnect: true,
        password: "correct horse battery staple".into(),
        ipv4: family.clone(),
        ipv6: family,
        known: true,
    };
    s.wifi_page.modal = Modal::Details(Box::new(WifiDetail::open(long, long, true)));
    s.wifi_page.details(long, details);
    crate::wifi::bind(&s.screen, &s.wifi_page.view(&s.net_now, false));
    check(s, "Wi-Fi, a profile's settings", failures);
}

/// Profiles with the longest names a label makes, and the View popup over them.
fn boot(run: &mut Run, failures: &mut Vec<String>) {
    let entry = |version: &str| Entry {
        id: format!("901-flipperos-{version}"),
        version: version.into(),
        short: version.chars().take(18).collect(),
        ..Default::default()
    };
    let profile = |name: &str, origin: &str, last_used: &str| Profile {
        name: name.into(),
        origin: origin.into(),
        last_used: last_used.into(),
        dev: "/dev/sda3".into(),
        disk: "/dev/sda".into(),
        kind: "UFS",
        entries: vec![entry("7.4.0-rc6-g008639948085")],
        ..Default::default()
    };
    let profiles = vec![
        profile(
            "@Desktop-Computer__Work-and-Play-Long-Label__",
            "@Desktop-Computer_1634_stock",
            "now",
        ),
        profile("@TV-Media-Box-obsolete-1628", "@TV-Media-Box_1628_stock", "2026-12-20 10:00:00"),
        profile("@No-Graphics", "@No-Graphics_1634_stock", "never"),
    ];
    let mut menu = BootMenu::open(5, AutoStart::Off, Kernels::Modern, "7.4.0-rc6-g008639948085");
    menu.answer(Answer::Listing(Listing { profiles, first: Some(0), hidden: 0 }));
    let s = &mut run.shell;
    s.router.show(&s.screen, Screen::Boot);
    crate::screens::apply_boot(&s.screen, &menu);
    check(s, "OS Profiles", failures);
    menu.key(press(FlipperKey::View));
    crate::screens::apply_boot(&s.screen, &menu);
    check(s, "OS Profiles, View", failures);
}

/// Apps named as long as a manifest allows, in a folder, and the catalogue.
fn apps(run: &mut Run, failures: &mut Vec<String>) {
    let app = |name: &str, group: &[&str]| AppEntry {
        name: name.into(),
        key: name.to_lowercase().replace(' ', "-"),
        group: group.iter().map(|g| g.to_string()).collect(),
        wayland: "run".into(),
        ..Default::default()
    };
    let s = &mut run.shell;
    s.app_list.open(vec![
        app("Universal Radio Hacker Spectrum Analyzer", &[]),
        app("Wi-Fi Scanner", &["Network Tools For Everyone"]),
    ]);
    s.router.show(&s.screen, Screen::Apps);
    s.bind_app_list();
    check(s, "Apps", failures);

    s.mgr.open();
    s.router.show(&s.screen, Screen::Manager);
    s.bind_manager();
    check(s, "App Manager", failures);
    let _ = s.mgr.key(press(FlipperKey::Edit), s.app_list.apps.len());
    let listing = |name: &str, path: &str| catalogue::Listing {
        name: name.into(),
        path: path.into(),
        size: 123_456_789,
        ..Default::default()
    };
    s.mgr.catalogue(Some(Ok(vec![
        listing("Universal Radio Hacker Spectrum Analyzer", "Radio/urh.AppImage"),
        listing("Breathing LED", "Test Tools For Everyone/breathing-led.fap.py"),
    ])));
    s.bind_manager();
    check(s, "App Manager, Install", failures);
}

#[test]
fn no_text_runs_into_other_text() {
    let mut run = Run::new();
    let mut failures = Vec::new();

    run.open(&["Network"]);
    check(&run.shell, "Network", &mut failures);
    run.shell.menu.leave();

    // The finder itself: a label set over its value is found.
    let s = &mut run.shell;
    s.router.show(&s.screen, Screen::Detail);
    s.screen.set_detail_rows(crate::detail::detail_rows(&[flipper_vmodel::detail::DetailRow {
        label: "A label long enough to reach".into(),
        value: "the value column".into(),
        ..Default::default()
    }]));
    check(s, "finder", &mut failures);
    assert!(!failures.is_empty(), "a label over its value was not found");
    failures.clear();

    for (what, which, readings) in [
        ("System", Detail::System, vec![Reading::System(Box::new(system()))]),
        ("Routing Info", Detail::Routing, vec![Reading::Routing(routes())]),
        ("Battery Info", Detail::Battery, vec![Reading::Battery(battery())]),
        ("Disk Info", Detail::Disk, vec![Reading::Disk(disks())]),
        (
            "Update Flipper OS",
            Detail::Profile,
            vec![
                Reading::ProfileList(flipper_sys::profile_update::parse_list(
                    "profile @Desktop-Computer desktop 1634 system\n\
                     profile @Basic basic 1634 pristine\n",
                )),
                Reading::ProfileChannels(Vec::new()),
            ],
        ),
    ] {
        open_detail(&mut run, which, readings);
        detail_page(&mut run, what, &mut failures);
    }

    wifi(&mut run, &mut failures);
    boot(&mut run, &mut failures);
    apps(&mut run, &mut failures);

    assert!(failures.is_empty(), "text drawn over something:\n{}", failures.join("\n"));
}
