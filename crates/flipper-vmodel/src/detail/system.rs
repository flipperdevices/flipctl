//! System Info, Software Revisions, Disk, Battery and Routing: rows built from what was read.

use super::*;

/// routing.js: a "Default gateways:" heading, then one line per route.
pub(super) fn routing_rows(routes: &[Route]) -> Vec<DetailRow> {
    let mut out = vec![text("Default gateways:")];
    if routes.is_empty() {
        out.push(dim("No default routes", ""));
        return out;
    }
    for r in routes {
        let label = format!("{} via {}", r.family, r.dev);
        if r.gateway.is_empty() {
            out.push(row(&label, ""));
        } else {
            out.extend(long(&label, &r.gateway));
        }
        if let Some(m) = r.metric {
            out.push(dim("metric", &m.to_string()));
        }
    }
    out
}

/// One disk: a used/total line, then its bar.
///
/// Two divergences from diskspace.js, both because it runs `df -k <device>`
/// and reads the second output line whatever it is. With no card mounted that
/// line is the first filesystem df happens to list, so it reports udev as the
/// SD card; and its hardcoded `/dev/mmcblk0p2` is the 4MB metadata partition
/// on this board rather than the 29.7GB data one. Reading statvfs on the
/// mount point, and picking the card's partition by size, fixes both.
fn one_disk(label: &str, d: &Disk) -> Vec<DetailRow> {
    if !d.mounted {
        return vec![row(label, "Not mounted")];
    }
    let pct = if d.total_gb > 0.0 { (d.used_gb / d.total_gb * 100.0).round() as i32 } else { 0 };
    vec![
        row(label, &format!("{:.1}/{:.1} GB", d.used_gb, d.total_gb)),
        gauge(&format!("{pct}%"), pct),
    ]
}

/// The largest QR version the panel holds a pixel a module, with the four modules
/// of quiet zone above and below that the standard asks for.
pub fn qr_max_version() -> u8 {
    let room = i32::from(flipper_gfx::PANEL_H) - 2 * 4;
    ((room - 17) / 4).clamp(1, 40) as u8
}

/// What to call a component the installer wrote. Short, because it also names
/// the next-section key on Software Revisions.
fn part_label(name: &str) -> &'static str {
    match name {
        "u-boot" => "U-Boot",
        "rootfs" => "Root FS",
        "boot-menu" => "Boot menu",
        "recovery" => "Recovery",
        "mcu-firmware" => "MCU",
        _ => "Install",
    }
}

/// A build's number and when, to the minute: `#23 2026-10-10 02:19`.
fn build_text(build: &sysinfo::Installed) -> String {
    let when: String = build.built.replacen('T', " ", 1).chars().take(16).collect();
    let number = build.number.map(|n| format!("#{n}")).unwrap_or_default();
    format!("{number} {when}").trim().to_string()
}

/// What the machine was installed from, each build with its label and what to
/// say about it: the bundle, by its channel, or each component of a custom install.
fn builds(install: &sysinfo::Install) -> Vec<(&'static str, String, &sysinfo::Installed)> {
    match &install.bundle {
        Some(b) => {
            vec![("Bundle", format!("{} {}", b.name, build_text(b)).trim().to_string(), b)]
        }
        None => install.parts.iter().map(|p| (part_label(&p.name), build_text(p), p)).collect(),
    }
}

/// What an update put on a part: the update directory's version, or the build's
/// number off the build server.
fn update_version(u: &sysinfo::Installed) -> String {
    if u.version.is_empty() {
        u.number.map(|n| format!("#{n}")).unwrap_or_default()
    } else {
        u.version.clone()
    }
}

/// How the machine was installed, under Installed: a bundle by its number, or a
/// custom install followed by the number of each build in it. `current`, the
/// running profile and its build, goes after the install type, before the builds.
/// Then what has been updated since, each part's latest. The dates are on
/// Software Revisions.
fn install_rows(install: &sysinfo::Install, current: Vec<DetailRow>) -> Vec<DetailRow> {
    let number = |b: &sysinfo::Installed| b.number.map(|n| format!("#{n}")).unwrap_or_default();
    let mut out: Vec<DetailRow> = match &install.bundle {
        Some(b) => std::iter::once(row("Install Type", format!("Bundle {}", number(b)).trim()))
            .chain(current)
            .collect(),
        None if install.parts.is_empty() => current,
        None => std::iter::once(row("Install Type", "Custom"))
            .chain(current)
            .chain(install.parts.iter().map(|p| row(part_label(&p.name), &number(p))))
            .collect(),
    };
    if !install.updates.is_empty() {
        out.push(row("Updated", ""));
        for u in &install.updates {
            out.extend(long(part_label(&u.name), &update_version(u)));
        }
    }
    out
}

/// Software Revisions: what each installed build was made from, a section per
/// build, its sources as a table. A hash is cut to the right column's width, the
/// QR carries them whole.
fn revisions_table(install: &sysinfo::Install) -> Vec<(&'static str, Vec<(DetailRow, String)>)> {
    let mut sections: Vec<_> = builds(install)
        .into_iter()
        .map(|(label, summary, build)| {
            let mut out: Vec<_> =
                long(label, &summary).into_iter().map(|r| (r, String::new())).collect();
            for s in &build.sources {
                out.extend(table_row(&s.codebase, &s.branch, &s.revision));
            }
            (label, out)
        })
        .collect();
    // Every update in one section: a build off the build server with its sources,
    // a version of the update directory with its channel and file's hash.
    let mut out = Vec::new();
    for u in &install.updates {
        let summary = if u.version.is_empty() { build_text(u) } else { u.version.clone() };
        out.extend(long(part_label(&u.name), &summary).into_iter().map(|r| (r, String::new())));
        if !u.channel.is_empty() {
            out.push((row("Channel", &u.channel), String::new()));
            out.extend(table_row("sha256", "", &u.sha256));
        }
        for s in &u.sources {
            out.extend(table_row(&s.codebase, &s.branch, &s.revision));
        }
    }
    if !out.is_empty() {
        // The section's first row is its title, which no one update is.
        out.insert(0, (row("Updated", ""), String::new()));
        sections.push(("Updated", out));
    }
    sections
}

/// Software Revisions' sections, rows alone.
pub(super) fn revisions_sections(
    install: &sysinfo::Install,
) -> Vec<(&'static str, Vec<DetailRow>)> {
    revisions_table(install)
        .into_iter()
        .map(|(label, rows)| (label, rows.into_iter().map(|(r, _)| r).collect()))
        .collect()
}

/// Software Revisions' right column, in step with `joined(revisions_sections(..))`:
/// nothing for the divider between two sections.
pub(super) fn revisions_asides(install: &sysinfo::Install) -> Vec<String> {
    let mut out = Vec::new();
    for (i, (_, rows)) in revisions_table(install).into_iter().enumerate() {
        if i > 0 {
            out.push(String::new());
        }
        out.extend(rows.into_iter().map(|(_, aside)| aside));
    }
    out
}

/// Software Revisions as QR text: every build and every source, hashes whole.
pub(super) fn revisions_qr(install: &sysinfo::Install) -> Vec<String> {
    let mut out = Vec::new();
    for (label, summary, build) in builds(install) {
        out.push(format!("{label}: {summary}"));
        out.extend(
            build.sources.iter().map(|s| format!("{} {} {}", s.codebase, s.branch, s.revision)),
        );
    }
    for u in &install.updates {
        let label = part_label(&u.name);
        if u.version.is_empty() {
            out.push(format!("{label} update: {}", build_text(u)));
        } else {
            out.push(format!("{label} update: {} {} {}", u.channel, u.version, u.sha256));
        }
        out.extend(u.sources.iter().map(|s| format!("{} {} {}", s.codebase, s.branch, s.revision)));
    }
    out
}

/// What the machine is, what it runs, its storage, its radios and their
/// addresses, and how long it has been up. Long, so it scrolls.
pub(super) fn system_sections(s: &System) -> Vec<(&'static str, Vec<DetailRow>)> {
    let mut sections = Vec::new();
    let mut out = Vec::new();
    for (label, value) in [
        ("Model", s.model.as_str()),
        ("Hostname", &s.hostname),
        ("SoC", &s.soc),
        ("CPU", &s.cpu),
        ("CPU Serial", &s.serial),
    ] {
        out.extend(long(label, value));
    }
    out.push(row("Memory", &memory_text(s.mem_used, s.mem_total)));
    sections.push(("Device", std::mem::take(&mut out)));
    if let Some(m) = &s.mcu {
        for (label, value) in [("MCU", &m.version), ("Slot", &m.slot), ("Boot", &m.boot)] {
            out.extend(long(label, value));
        }
        sections.push(("MCU", std::mem::take(&mut out)));
    }
    out.extend(long("OS", &s.os));
    for (label, value) in [("Profile", s.profile.as_str()), ("Installed", &s.installed)] {
        out.extend(long(label, value));
    }
    let build = if s.build.is_empty() { String::new() } else { format!("#{}", s.build) };
    let current = long("Current Profile", format!("{} {build}", s.profile).trim());
    out.extend(install_rows(&s.install, current));
    out.extend(long("Kernel", &s.kernel));
    sections.push(("Software", std::mem::take(&mut out)));
    if let Some(u) = &s.ufs {
        for (label, value) in [
            ("UFS", u.name.as_str()),
            ("Size", &u.size),
            ("Version", &u.version),
            ("Link", &u.link),
            ("Life Used", &u.life),
            ("Health", &u.health),
        ] {
            out.extend(long(label, value));
        }
        sections.push(("UFS", std::mem::take(&mut out)));
    }
    match &s.sd {
        Some(c) => {
            for (label, value) in
                [("SD Card", c.name.as_str()), ("SD Size", &c.size), ("SD Type", &c.kind)]
            {
                out.extend(long(label, value));
            }
            let r = &c.ratings;
            for (label, value) in [
                ("SD Speed Class", &r.speed),
                ("SD UHS Grade", &r.uhs),
                ("SD Video Class", &r.video),
                ("SD App Class", &r.app),
            ] {
                if !value.is_empty() {
                    out.extend(long(label, value));
                }
            }
            // Only there when sudo answered: it asks the card, not sysfs.
            let w = &c.switch;
            if !w.speeds.is_empty() {
                for (label, value) in [
                    ("SD Speeds", &w.speeds),
                    ("SD Power Limit", &w.power),
                    ("SD Current", &w.current),
                    ("SD Commands", &w.commands),
                ] {
                    out.extend(long(label, value));
                }
            }
            for (label, value) in [
                ("SD Spec", &c.spec),
                ("SD Allocation Unit", &c.au),
                ("SD Perf", &c.perf),
                ("SD Discard", &c.discard),
                ("SD Made", &c.made),
                ("SD Serial", &c.serial),
                ("SD OEM", &c.oem),
                ("SD Rev", &c.rev),
            ] {
                out.extend(long(label, value));
            }
            if c.sduc {
                out.push(row("SD Boot", "no (SDUC)"));
            }
            if c.locked {
                out.push(row("SD Lock", "write-protected"));
            }
        }
        None => out.push(row("SD Card", "none")),
    }
    sections.push(("SD", std::mem::take(&mut out)));
    if let Some(p) = &s.pack {
        let b = battery(p);
        for (label, value) in [
            ("Battery", b.what),
            ("Capacity", b.capacity),
            ("Cycles", b.cycles),
            ("Batt Health", b.health),
        ] {
            out.extend(long(label, &value));
        }
        sections.push(("Battery", std::mem::take(&mut out)));
    }
    for (kind, what) in &s.radios {
        out.extend(long(kind, what));
    }
    sections.push(("Radios", std::mem::take(&mut out)));
    for (what, address) in &s.macs {
        out.extend(long(&format!("{what} MAC"), address));
    }
    sections.push(("MACs", std::mem::take(&mut out)));
    // Radios and addresses are pushed whether or not they found anything, and an
    // empty section is dropped below: a divider between nothing and nothing is a
    // line with no reason.
    out.extend(long("Uptime", &s.uptime));
    sections.push(("Uptime", out));
    sections.retain(|(_, rows)| !rows.is_empty());
    sections
}

/// The pack, as the page and its QR code both say it.
struct BatteryText {
    what: String,
    capacity: String,
    cycles: String,
    health: String,
}

fn battery(p: &sysinfo::Pack) -> BatteryText {
    let mah = |ua: u64| ua / 1000;
    let capacity = match (p.full, p.design) {
        (Some(f), Some(d)) => format!("{}/{} mAh", mah(f), mah(d)),
        _ => String::new(),
    };
    // How much of its design capacity the pack still holds, which is its wear.
    let worn = match (p.full, p.design) {
        (Some(f), Some(d)) if d > 0 => format!(" ({}%)", f * 100 / d),
        _ => String::new(),
    };
    let charge = p.capacity.map(|c| format!("{c}%")).unwrap_or_default();
    let mut what = [p.technology.as_str(), &charge]
        .into_iter()
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(", ");
    if !p.status.is_empty() {
        what = format!("{what} ({})", p.status.to_lowercase());
    }
    BatteryText {
        what,
        capacity,
        cycles: p.cycles.map_or(String::new(), |c| c.to_string()),
        health: format!("{}{worn}", p.health).trim().to_string(),
    }
}

/// What the page's QR code carries: less than the page, so the code can afford
/// the error correction its icon costs. Identity, software, the UFS, the pack and
/// the addresses; the SD card, radios and anything that changes by the minute
/// stay on the screen.
pub(super) fn system_qr(s: &System, commit: &str) -> Vec<String> {
    let dash = |v: &str| if v.is_empty() { "-".to_string() } else { v.to_string() };
    let mut out: Vec<(String, String)> = vec![
        ("Model".into(), s.model.clone()),
        ("Host".into(), s.hostname.clone()),
        ("SoC".into(), s.soc.clone()),
        ("CPU".into(), s.cpu.clone()),
        ("CPU Serial".into(), s.serial.clone()),
        ("Memory".into(), installed_text(s.mem_total)),
    ];
    if let Some(m) = &s.mcu {
        out.extend([
            ("MCU".into(), m.version.clone()),
            ("MCU Slot".into(), m.slot.clone()),
            ("MCU Boot".into(), m.boot.clone()),
        ]);
    }
    out.extend([
        ("OS".into(), s.os.clone()),
        ("Profile".into(), s.profile.clone()),
        ("Kernel".into(), s.kernel.clone()),
        ("flipctl".into(), commit.into()),
    ]);
    // The builds and not their sources: those are a line of ninety characters
    // each, and the code has to stay small enough for the panel to show.
    out.extend(builds(&s.install).into_iter().map(|(k, v, _)| (k.into(), v)));
    if let Some(u) = &s.ufs {
        out.extend([
            ("UFS".into(), u.name.clone()),
            ("Size".into(), u.size.clone()),
            ("Version".into(), u.version.clone()),
            ("Link".into(), u.link.clone()),
            ("Life Used".into(), u.life.clone()),
            ("Health".into(), u.health.clone()),
        ]);
    }
    if let Some(p) = &s.pack {
        let b = battery(p);
        out.extend([
            ("Battery".into(), b.what),
            ("Capacity".into(), b.capacity),
            ("Cycles".into(), b.cycles),
            ("Health".into(), b.health),
        ]);
    }
    out.extend(s.macs.iter().map(|(what, address)| (format!("{what} MAC"), address.clone())));
    out.into_iter().map(|(k, v)| format!("{k}: {}", dash(&v))).collect()
}

/// The page: its sections, a divider between each.
pub(super) fn system_rows(s: &System) -> Vec<DetailRow> {
    joined(system_sections(s))
}

/// Where the next-section key goes and what it says: the first row of the next
/// section below the top of the screen, by name, or the top from the last one.
/// Clamped to the last full screen, so a short last section is reached and not
/// passed, and the sections sharing that screen are skipped together.
pub fn next_stop(sections: &[(&'static str, usize)], offset: i32) -> (i32, &'static str) {
    let total = sections.iter().map(|(_, n)| n).sum::<usize>() + sections.len().saturating_sub(1);
    let last = (total as i32 - flipper_gfx::theme::count::DETAIL_VISIBLE_ROWS).max(0);
    let mut start = 0i32;
    for (i, (name, rows)) in sections.iter().enumerate() {
        if i > 0 && start.min(last) > offset {
            return (start.min(last), name);
        }
        start += *rows as i32 + 1;
    }
    (0, "Top")
}

/// Both disks: the machine's own storage, then the SD card.
pub(super) fn disk_rows(d: &Disks) -> Vec<DetailRow> {
    let mut out = one_disk(d.internal_kind, &d.internal);
    out.push(divider());
    out.extend(one_disk("SD Card", &d.sd));
    out
}

/// power.js: status and time left, the capacity bar, then the electricals.
pub(super) fn battery_rows(b: &Battery) -> Vec<DetailRow> {
    if !b.available {
        return vec![row("Battery", "Not found")];
    }
    let charging = b.status == "Charging";
    let full = b.status == "Full";
    // The prototype shows time-to-full while charging and time-to-empty while
    // discharging, and nothing at all when full.
    let left = if charging {
        b.time_to_full
    } else if full {
        None
    } else {
        b.time_to_empty
    };
    let time = match left {
        Some(_) => format!("{} left", fmt_time(left)),
        None => String::new(),
    };
    let cap = b.capacity.unwrap_or(0);

    let mut out = vec![row(&b.status, &time), gauge(&format!("{cap}%"), cap), divider()];
    out.push(row(
        "Charge",
        &match (b.charge_now, b.charge_full) {
            (Some(n), Some(f)) => format!("{n:.3}/{f:.3} Ah"),
            _ => "--".into(),
        },
    ));
    out.push(row("Voltage", &b.voltage.map_or("--".into(), |v| format!("{v:.3} V"))));
    out.push(row("Current", &b.current.map_or("--".into(), |v| format!("{v:.3} A"))));
    out.push(row("Power", &b.power.map_or("-- W".into(), |v| format!("{v:.3} W"))));
    if let Some(t) = b.temp {
        // sysfs reports tenths of a degree.
        out.push(row("Temp", &format!("{:.1} C", t as f32 / 10.0)));
    }
    out
}
