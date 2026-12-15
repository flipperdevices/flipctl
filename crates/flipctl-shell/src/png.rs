//! One frame, rendered headlessly to an 8-bit greyscale PNG.

#[cfg(feature = "slint")]
pub fn png(
    path: &str,
    press: Option<i32>,
    which: Option<String>,
    select: Option<i32>,
    modal: bool,
) -> std::io::Result<()> {
    use std::time::Duration;

    use flipper_ui::slint_render::{render_frame, FlipperSlintPlatform};
    use flipper_ui::ui::Screen;
    use flipper_ui::{PANEL_H, PANEL_W};
    use slint::ComponentHandle;

    use crate::apps::{
        apply_manager, manager_info_rows, manager_info_trail, offer_labels, offer_notice,
    };
    use crate::dialog::{apply_text_input, DIALOG_MAX_LINES, DIALOG_TEXT_W};
    use crate::screens::{apply_idle, apply_status, show_idle_anim};
    use crate::{demo, detail, wifi};

    let window = FlipperSlintPlatform::install();
    // Root defaults to the idle screen, which is what a headless render shows.
    let screen = demo::build();
    screen.show().expect("show");
    let mut status = flipper_ui::StatusSource::new(Duration::from_millis(0));
    if let Some(now) = status.poll() {
        apply_status(&screen, now);
    }
    apply_idle(&screen, &flipper_ui::status::Idle::read_all(), 0);
    if let Some(slot) = press {
        screen.set_idle_pressed_slot(slot);
    }

    // The Desktop Computer and Basic home screens, under that profile's name whatever this
    // machine booted.
    match which.as_deref() {
        Some("desktop") => {
            screen.set_idle_classic(false);
            screen.set_has_profile(true);
            screen.set_profile("Desktop Computer".into());
            show_idle_anim(&screen, true);
            screen.set_idle_anim_frame(select.unwrap_or(0));
        }
        Some("basic") => {
            let (line, _) = flipper_ui::mascot::JOKES[0];
            screen.set_idle_classic(false);
            screen.set_has_profile(true);
            screen.set_profile("Basic".into());
            screen.set_idle_mascot(true);
            screen.set_idle_talk(select.unwrap_or(0) > 0);
            screen.set_idle_mouth(select == Some(2));
            screen.set_idle_joke(line.into());
            screen.set_idle_joke_typed(line.into());
        }
        _ => {}
    }

    // Any menu level can be rendered on its own, which is the only way to check a
    // submenu's geometry without a device in front of you.
    if let Some(name) = which.as_deref().filter(|n| !matches!(*n, "desktop" | "basic")) {
        let net = flipper_ui::net::NetSource::spawn().get();
        // The Network menu's 5G Modem entries come from ModemManager, which the
        // watcher reads on a thread of its own: give it its first reading.
        if name == "network" {
            let until = std::time::Instant::now() + Duration::from_secs(3);
            let _ = flipper_ui::modem_manager::modems();
            while flipper_ui::modem_manager::generation() == 0 && std::time::Instant::now() < until
            {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        let menu = match name {
            "network" => &demo::NETWORK,
            "settings" => &demo::SETTINGS,
            "leds" => &demo::LEDS,
            "power" => &demo::POWER,
            "haptics" => &demo::HAPTICS,
            "system-menu" => &demo::SYSTEM,
            _ => &demo::MAIN,
        };
        demo::apply_menu(&screen, menu, &net);
        screen.set_selected(select.unwrap_or(0));
        screen.set_screen(Screen::Menu);
    }
    // The app manager, over whatever the Apps folders hold: `manager` is the View
    // tab with `--select` on a row, `manager-info` that row's info page, and
    // `manager-install` the Install tab against whatever `FLIPCTL_APPS_URL` names.
    //
    // The catalogue is fetched here and waited for, which the render loop may never
    // do: this render is one frame and then the process ends, so there is nothing to
    // keep responsive and no thread worth starting.
    if let Some(name) =
        which.as_deref().filter(|n| matches!(*n, "manager" | "manager-info" | "manager-install"))
    {
        let apps = flipper_ui::bundle::discover_all(&flipper_ui::app::roots());
        let at = select.unwrap_or(0).max(0) as usize;
        if name == "manager-install" {
            let (offers, pickable) = match flipper_ui::catalogue::fetch_index() {
                Ok(offers) => (offer_labels(&offers, &flipper_ui::app::roots()), true),
                Err(e) => (offer_notice(&e.short()), false),
            };
            // Scrolled far enough to show the selected row, so a list longer than the
            // screen can be checked past its first page.
            let visible = flipper_ui::theme::count::LIST_VISIBLE_ROWS as usize;
            let scroll = (at + 1).saturating_sub(visible);
            apply_manager(&screen, &apps, &offers, pickable, true, at as i32, scroll as i32);
            screen.set_screen(Screen::Manager);
        } else if name == "manager-info" {
            if let Some(app) = apps.get(at) {
                let rows = manager_info_rows(app);
                screen.set_detail_rows(slint::ModelRc::new(slint::VecModel::from(rows)));
                let remove = if app.shipped() { "" } else { "Uninstall" };
                screen.set_detail_buttons(demo::labels(&["", "", "", "Run", remove]));
                screen.set_breadcrumb(manager_info_trail(app).as_str().into());
                screen.set_screen(Screen::ManagerInfo);
            }
        } else {
            apply_manager(&screen, &apps, &[], false, false, at as i32, 0);
            screen.set_screen(Screen::Manager);
        }
    }
    // Any detail screen can be rendered on its own, with whatever the host it
    // runs on actually reports.
    if let Some(name) = which.as_deref() {
        let want = match name {
            "system" | "system-qr" => Some(demo::Detail::System),
            "revisions" | "revisions-qr" => Some(demo::Detail::Revisions),
            "ethernet" => Some(demo::Detail::Ethernet),
            "routing" => Some(demo::Detail::Routing),
            "disk" => Some(demo::Detail::Disk),
            "battery" => Some(demo::Detail::Battery),
            "modem" | "modem-device" | "modem-sim" | "modem-signal" | "modem-network"
            | "modem-config" => Some(demo::Detail::Modem),
            "update" => Some(demo::Detail::Update),
            "profile" => Some(demo::Detail::Profile),
            _ => None,
        };
        if let Some(want) = want {
            let mut open = detail::Live::open(want);
            // The 5G Modem app's pages by name, and its main page's cursor by --select.
            if let detail::Live::Modem(m) = &mut open {
                use flipper_ui::modem::Page;
                m.page = match name {
                    "modem-device" => Page::Device,
                    "modem-sim" => Page::Sim,
                    "modem-signal" => Page::Signal,
                    "modem-network" => Page::Network,
                    "modem-config" => Page::Config,
                    _ => Page::Main,
                };
                if m.page == Page::Main {
                    m.selected = select.unwrap_or(0).max(0) as usize;
                }
            }
            // The pollers are threads; give the first fetch a moment to land. The
            // modem's: its focus asks ModemManager for the SIM, the bearer and the
            // cells, and the speed needs two readings a second apart.
            std::thread::sleep(Duration::from_millis(1200));
            if let detail::Live::Modem(m) = &open {
                m.take_dirty();
                std::thread::sleep(Duration::from_millis(1100));
                m.take_dirty();
            }
            let applying = detail::Applying::No;
            // Ethernet draws cards on its own screen rather than rows.
            if let detail::Live::Ethernet(w) = &open {
                screen.set_eth_links(slint::ModelRc::new(slint::VecModel::from(
                    detail::eth_links(&w.get()),
                )));
                screen.set_eth_selected(select.unwrap_or(0));
                screen.set_breadcrumb("> Network > Ethernet".into());
                screen.set_screen(Screen::Ethernet);
            }
            // The two update screens read the build server in a thread. A frame of
            // one saying so is not the frame worth looking at, so this waits for the
            // answer, bounded: a server that is down still gets its frame.
            let loading = |open: &detail::Live| match open {
                detail::Live::Update(u) => u.loading(),
                detail::Live::Profile(p) => p.loading() || p.checking_parts(),
                _ => false,
            };
            let until = std::time::Instant::now() + Duration::from_secs(30);
            while loading(&open) && std::time::Instant::now() < until {
                std::thread::sleep(Duration::from_millis(50));
                open.take_dirty();
            }
            let rows = open.rows(&applying);
            if name.ends_with("-qr") {
                screen.set_detail_qr(
                    open.qr_lines().and_then(|l| detail::qr_image(&l)).unwrap_or_default(),
                );
                screen.set_detail_buttons(demo::labels(&["", "", "", "", ""]));
            } else {
                screen.set_detail_buttons(demo::labels(
                    &open.buttons(&applying, select.unwrap_or(0)),
                ));
            }
            screen.set_detail_rows(slint::ModelRc::new(slint::VecModel::from(rows)));
            screen.set_detail_selected(open.selected_row());
            screen.set_detail_asides(open.asides());
            screen.set_detail_offset(select.unwrap_or(0));
            let (at_start, at_end) = open.chevron_ends();
            screen.set_detail_at_start(at_start);
            screen.set_detail_at_end(at_end);
            // Routing info and 5G Modem live under Network, the rest under
            // Settings, which is what the real breadcrumb derives from the stack.
            let parent = match want {
                demo::Detail::Routing | demo::Detail::Modem | demo::Detail::Ethernet => "Network",
                demo::Detail::Battery => "Settings > Power",
                _ => "Settings > System",
            };
            let leaf = match want {
                demo::Detail::Revisions => {
                    format!("{} > {}", demo::Detail::System.title(), want.title())
                }
                _ => want.title().to_string(),
            };
            let leaf = match &open {
                detail::Live::Modem(m) if m.page != flipper_ui::modem::Page::Main => {
                    format!("{leaf} > {}", m.page.title())
                }
                _ => leaf,
            };
            if let Some(m) = open.modem_main() {
                detail::apply_modem(&screen, m);
                screen.set_breadcrumb(format!("> {parent} > {leaf}").as_str().into());
                screen.set_screen(Screen::Modem);
            } else if !matches!(open, detail::Live::Ethernet(_)) {
                screen.set_breadcrumb(format!("> {parent} > {leaf}").as_str().into());
                screen.set_screen(Screen::Detail);
            }
        }
    }
    // The passphrase keyboard as a failed join brings it back, with nmcli's reason.
    // `passphrase-long` is one too long for it, read first in a dialog over it, and
    // `passphrase-new` the keyboard as it opens, before anything is typed.
    if let Some(name) = which.as_deref().filter(|n| n.starts_with("passphrase")) {
        let input = flipper_ui::keyboard::TextInput::new("Password for cybercats", "");
        let stderr = if name == "passphrase-long" {
            "Warning: password for '802-11-wireless-security.psk' not given in 'passwd-file' \
             and nmcli cannot ask without '--ask' option.\n\
             Error: Connection activation failed: Secrets were required, but not provided.\n"
        } else {
            "Error: 802-11-wireless-security.key-mgmt: property is missing.\n"
        };
        let warning = match name {
            "passphrase-new" => wifi::passphrase_warning("").to_string(),
            _ => wifi::reason(stderr),
        };
        apply_text_input(&screen, &input, &warning, true);
        if name == "passphrase-long" {
            let lines =
                flipper_ui::font::wrap(&wifi::whole(stderr), DIALOG_TEXT_W, DIALOG_MAX_LINES);
            let lines: Vec<slint::SharedString> = lines.iter().map(|l| l.as_str().into()).collect();
            screen.set_modal_lines(slint::ModelRc::new(slint::VecModel::from(lines)));
            screen.set_modal_left("Back".into());
        }
        screen.set_screen(Screen::TextInput);
    }
    if modal {
        screen.set_modal_lines(slint::ModelRc::new(slint::VecModel::from(vec![
            slint::SharedString::from("To use 5G Modem you need"),
            slint::SharedString::from("to turn off Airplane Mode"),
        ])));
        screen.set_modal_left("Cancel".into());
        screen.set_modal_right("Turn Off".into());
    }
    slint::platform::update_timers_and_animations();

    let frame = render_frame(&window).expect("the first frame always paints");
    let bytes: Vec<u8> = frame.iter().map(|p| p.0).collect();

    let file = std::fs::File::create(path)?;
    let mut encoder =
        png::Encoder::new(std::io::BufWriter::new(file), u32::from(PANEL_W), u32::from(PANEL_H));
    encoder.set_color(png::ColorType::Grayscale);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .map_err(std::io::Error::other)?
        .write_image_data(&bytes)
        .map_err(std::io::Error::other)?;

    eprintln!("wrote {path}");
    Ok(())
}

#[cfg(not(feature = "slint"))]
pub fn png(
    _path: &str,
    _press: Option<i32>,
    _which: Option<String>,
    _select: Option<i32>,
    _modal: bool,
) -> std::io::Result<()> {
    Err(std::io::Error::other("rebuild with --features slint"))
}
