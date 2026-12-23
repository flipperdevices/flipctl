//! Walks the flipper-ui component set on the panel, or headlessly to a PNG.
//!
//! Modes:
//!   --panel        DRM/KMS + evdev on the device (needs the `device` feature)
//!   --wayland      a compositor owns the panel; we are a client of it
//!   --png <path>   render one frame and exit (needs the `slint` feature)
//!
//! On the panel: up and down move the selection, ok flashes the press state,
//! back or esc exits.

use std::process::ExitCode;

use flipctl_shell::{panel, png, Options};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |flag: &str| args.iter().any(|a| a == flag);
    let value =
        |flag: &str| args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).cloned();

    if has("--help") || args.is_empty() {
        eprintln!("{}", USAGE);
        return ExitCode::SUCCESS;
    }

    // Hand a bundle to the flipctl that owns the panel. What a bundle's AppRun does
    // when a desktop starts it, so it is in every build.
    if args.first().map(String::as_str) == Some("open") {
        return open_bundle(args.get(1).map(String::as_str));
    }
    if args.first().map(String::as_str) == Some("sd-modes") {
        return sd_modes();
    }
    if args.first().map(String::as_str) == Some("sim-sel") {
        return sim_sel(args.get(1).map(String::as_str));
    }

    let result = if has("--panel") || has("--headless") || has("--wayland") {
        let frames = value("--frames").and_then(|v| v.parse::<u64>().ok());
        // Set before anything opens a device: the GPU path reads it when it loads
        // GBM, and the default it probes for is this board's own render node.
        if let Some(node) = value("--render-node") {
            std::env::set_var("FLIPCTL_RENDER_NODE", node);
        }
        panel(Options {
            kms_device: value("--kms-device"),
            max_frames: frames,
            auto: has("--auto") || has("--bench"),
            bench: has("--bench"),
            remote: value("--remote"),
            assets: value("--assets"),
            headless: has("--headless"),
            peer: value("--peer"),
            wayland: has("--wayland"),
            // Old kernels are hidden unless asked for: see the boot menu.
            kernels: if has("--all-kernels") {
                flipper_sys::boot::Kernels::All
            } else {
                flipper_sys::boot::Kernels::Modern
            },
        })
    } else if let Some(path) = value("--png") {
        png(
            &path,
            value("--press").and_then(|v| v.parse::<i32>().ok()),
            value("--screen"),
            value("--select").and_then(|v| v.parse::<i32>().ok()),
            has("--modal"),
        )
    } else {
        eprintln!("{}", USAGE);
        return ExitCode::FAILURE;
    };

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("flipctl: {e}");
            ExitCode::FAILURE
        }
    }
}

/// `flipctl sd-modes`: what the SD card supports and has selected, for System info,
/// which runs it through sudo. Takes no device: it asks the SD card and nothing else.
fn sd_modes() -> ExitCode {
    use flipper_sys::sysinfo;
    match sysinfo::sd_disk().and_then(|disk| sysinfo::sd_switch_status(&disk)) {
        Some(status) => {
            print!("{}", sysinfo::sd_switch_of(&status).to_text());
            ExitCode::SUCCESS
        }
        None => ExitCode::FAILURE,
    }
}

/// `flipctl sim-sel [physical|esim]`: which card the board's SIM selector has the M.2
/// modem on, or put it on one. The 5G Modem app runs it through sudo, since only
/// root may open the SoC's GPIO chips.
fn sim_sel(to: Option<&str>) -> ExitCode {
    use flipper_sys::simsel::{self, Card};
    let Some(to) = to else {
        return match simsel::read_here() {
            Some(card) => {
                println!("{}", card.word());
                ExitCode::SUCCESS
            }
            None => ExitCode::FAILURE,
        };
    };
    let Some(card) = Card::from_word(to) else {
        eprintln!("usage: flipctl sim-sel [physical|esim]");
        return ExitCode::from(2);
    };
    match simsel::set_here(card) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("flipctl: sim-sel: {e}");
            ExitCode::FAILURE
        }
    }
}

/// `flipctl open FILE`: the desktop side of the hand-off.
///
/// Exit 0 when the app is on the panel, 1 when flipctl refused, 2 when nothing is
/// listening, so AppRun can tell the three apart.
fn open_bundle(path: Option<&str>) -> ExitCode {
    use flipper_host::ipc::{send, Reply, Request};
    let Some(path) = path else {
        eprintln!("usage: flipctl open FILE");
        return ExitCode::from(1);
    };
    let path = match std::fs::canonicalize(path) {
        Ok(path) => path,
        Err(e) => {
            eprintln!("flipctl: {path}: {e}");
            return ExitCode::from(1);
        }
    };
    match send(&Request::Open(path)) {
        Reply::Ok(what) => {
            eprintln!("ok {what}");
            ExitCode::SUCCESS
        }
        Reply::Refused(why) => {
            eprintln!("flipctl: {why}");
            ExitCode::from(1)
        }
        Reply::NotRunning => {
            eprintln!("flipctl: not running");
            ExitCode::from(2)
        }
    }
}

const USAGE: &str = "\
usage: flipctl [--panel [--kms-device PATH]] [--png PATH]
       flipctl open FILE
       flipctl sd-modes
       flipctl sim-sel [physical|esim]

  open FILE      put an AppImage on the panel through the running flipctl, which
                 is what a bundle's AppRun does when a desktop starts it
  sd-modes       what the SD card supports and has selected: speeds, power
                 limit, current, command system. Asks the card with CMD6 in
                 check mode, which needs root
  sim-sel        which card the board's SIM selector puts the M.2 modem on, or
                 move it to one. Needs root; the modem reads the card again
                 only when it restarts

  --panel        drive the real 256x144 SPI panel and its buttons
  --wayland      present to the compositor that owns the panel, and take its keys
  --kms-device   override device autodetection (default: probe /dev/dri/card*
                 for the flipper_one_display driver)
  --render-node  which GPU to convert app frames with, e.g. /dev/dri/renderD129
                 (default: this board's node, then /dev/dri/renderD128)
  --frames N     exit after N committed frames, reporting timings
  --auto         advance the selection on a timer, so frames are produced
                 without anyone pressing a button
  --bench        redraw as fast as the panel accepts, to measure the ceiling
  --remote ADDR  also serve the browser view, e.g. [::]:8080
  --headless     serve the browser view only: no KMS, no buttons. Lets cog keep
                 the panel, so the prototype and this can be compared live
  --peer H:P     a host:port running the fake-flipctl2 prototype; / then serves
                 the side-by-side comparison and /device the photo view
  --all-kernels  list every boot entry, including kernels older than the menu
                 shows by default
  --assets DIR   where device.png lives (default: crates/flipper-ui/assets/remote)
  --png PATH     render one frame headlessly and write an 8-bit greyscale PNG
  --screen NAME  with --png, render a menu level: main, network, settings,
                 power, haptics, system-menu or leds; a detail screen by name
                 (system, ethernet, routing, disk, battery, modem, update);
                 manager and manager-info; or the Desktop Computer and Basic
                 home screens, desktop (--select is the animation frame) and
                 basic (--select 1 shows the bubble, 2 with the mouth open)
  --select N     with --screen, which row is selected
  --modal        with --png, draw the airplane-block dialog over the screen
  --press SLOT   with --png, draw soft slot SLOT in its pressed state. The real
                 flash is 30ms, too brief to catch over the remote view

Switches read from the environment, all off unless set:
  FLIPCTL_KEYLOG    every key, and where it was sent
  FLIPCTL_PERFLOG   the per-second cost of hosting an app and of taking cards
  FLIPCTL_FRAMELOG  how much of a captured frame is not black, every tenth one";
