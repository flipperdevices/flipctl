//! How a reading reads on screen, shared with the browser view.

use super::*;

// ── How readings show ───────────────────────────────────────────────────────────

/// Seconds as the prototype's `fmtTime`: hours and minutes, or minutes and
/// seconds, or seconds.
pub fn fmt_time(sec: Option<i64>) -> String {
    let Some(sec) = sec.filter(|s| *s >= 0) else {
        return "--".into();
    };
    let (h, m, s) = (sec / 3600, (sec % 3600) / 60, sec % 60);
    if h > 0 {
        format!("{h}h {m:02}m")
    } else if m > 0 {
        format!("{m}m {s:02}s")
    } else {
        format!("{s}s")
    }
}

/// A link rate as `formatSpeed`: megabits until it reaches a gigabit.
pub fn format_speed(mbps: Option<i64>) -> String {
    let Some(mb) = mbps.filter(|v| *v > 0) else {
        return String::new();
    };
    if mb >= 1000 {
        let gb = mb as f64 / 1000.0;
        if gb.fract() == 0.0 {
            format!("{gb:.0}Gb/s")
        } else {
            format!("{gb:.1}Gb/s")
        }
    } else {
        format!("{mb}Mb/s")
    }
}

/// NetworkManager's method name as the page labels it, from `formatDhcp`.
pub fn format_method(method: &str) -> String {
    match method {
        "auto" => "DHCP Client".into(),
        "manual" => "Static".into(),
        "shared" => "DHCP Server".into(),
        "link-local" => "Link-local".into(),
        "disabled" | "" => String::new(),
        other => other.into(),
    }
}

/// `0.7/8 GB`: used to a tenth, and what is fitted in whole gigabytes, both binary,
/// the units RAM is sold in. The firmware's couple of megabytes below the ranges the
/// tree describes is why the total is rounded rather than truncated.
pub fn memory_text(used: u64, installed: u64) -> String {
    format!("{:.1}/{}", used as f64 / GIB, installed_text(installed))
}

/// What is fitted, in whole binary gigabytes: `8 GB`.
pub fn installed_text(installed: u64) -> String {
    format!("{:.0} GB", (installed as f64 / GIB).round())
}

const GIB: f64 = (1u64 << 30) as f64;

/// A part's row's right-hand side.
pub fn part_value(status: &component::Status) -> String {
    match &status.state {
        component::State::Checking => "..".into(),
        component::State::Absent | component::State::Unknown(_) => "-".into(),
        component::State::Current => "Up to date".into(),
        component::State::Offer(b) => b.version.clone(),
    }
}

/// An offer's channel as the panel shows it: a directory channel by its label, a
/// build server branch as it is.
pub fn branch_label(branch: &str) -> String {
    if component::CHANNEL_ORDER.contains(&branch) {
        component::channel_label(branch)
    } else {
        branch.to_string()
    }
}

/// check-profile's word, as a person reads it.
pub fn state_text(word: &str) -> &'static str {
    match word {
        "pristine" => "Pristine",
        "booted" => "Booted",
        "customized" => "Customized",
        "packages" => "Packages changed",
        "system" => "System files changed",
        _ => "Unknown",
    }
}
