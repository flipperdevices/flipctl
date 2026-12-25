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

    use flipper_ui::slint_render::FlipperSlintPlatform;
    use flipper_ui::ui::Screen;
    use slint::ComponentHandle;

    use crate::apps::{
        apply_manager, manager_info_rows, manager_info_trail, offer_labels, offer_notice,
    };
    use crate::dialog::{apply_text_input, DIALOG_MAX_LINES, DIALOG_TEXT_W};
    use crate::screens::{apply_idle, apply_status, show_idle_anim};
    use crate::{detail, menu};

    let window = FlipperSlintPlatform::install();
    // Root defaults to the idle screen, which is what a headless render shows.
    let screen = menu::build();
    screen.show().expect("show");
    let mut status = flipper_sys::StatusSource::new(Duration::from_millis(0));
    if let Some(now) = status.poll() {
        apply_status(&screen, now);
    }
    apply_idle(&screen, &flipper_sys::status::Idle::read_all(), 0);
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
            let (line, _) = flipper_vmodel::mascot::JOKES[0];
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
        let net = flipper_sys::net::NetSource::spawn().get();
        // The Network menu's 5G Modem entries come from ModemManager, which the
        // watcher reads on a thread of its own: give it its first reading.
        if name == "network" {
            let until = std::time::Instant::now() + Duration::from_secs(3);
            let _ = flipper_sys::modem_manager::modems();
            while flipper_sys::modem_manager::generation() == 0 && std::time::Instant::now() < until
            {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        let menu = match name {
            "network" => &menu::NETWORK,
            "settings" => &menu::SETTINGS,
            "leds" => &menu::LEDS,
            "power" => &menu::POWER,
            "haptics" => &menu::HAPTICS,
            "system-menu" => &menu::SYSTEM,
            _ => &menu::MAIN,
        };
        menu::apply_menu(&screen, menu, &net);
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
        let apps = flipper_host::bundle::discover_all(&flipper_host::app::roots());
        let at = select.unwrap_or(0).max(0) as usize;
        if name == "manager-install" {
            let (offers, pickable) = match flipper_host::catalogue::fetch_index() {
                Ok(offers) => {
                    let here = flipper_host::catalogue::have_all(
                        &offers,
                        &flipper_host::app::roots(),
                        &apps,
                    );
                    (offer_labels(&offers, &here), true)
                }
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
                let rows = manager_info_rows(app, flipper_host::app::footprint(app));
                screen.set_detail_rows(detail::detail_rows(&rows));
                let remove = if app.shipped() { "" } else { "Uninstall" };
                screen.set_detail_buttons(menu::labels(&["", "", "", "Run", remove]));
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
            "system" | "system-qr" => Some(menu::Detail::System),
            "revisions" | "revisions-qr" => Some(menu::Detail::Revisions),
            "ethernet" => Some(menu::Detail::Ethernet),
            "routing" => Some(menu::Detail::Routing),
            "disk" => Some(menu::Detail::Disk),
            "battery" => Some(menu::Detail::Battery),
            "modem" | "modem-device" | "modem-sim" | "modem-signal" | "modem-network"
            | "modem-config" => Some(menu::Detail::Modem),
            "update" => Some(menu::Detail::Update),
            "profile" => Some(menu::Detail::Profile),
            _ => None,
        };
        if let Some(want) = want {
            let mut page = detail::Page::default();
            let first = page.open(detail::Live::open(want));
            // The 5G Modem app's pages by name, and its main page's cursor by --select.
            if let Some(detail::Live::Modem(m)) = page.live.as_mut() {
                use flipper_vmodel::modem::Page;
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
            let mut feeds = detail::Feeds::default();
            feeds.follow(&page);
            for out in first {
                if let flipper_vmodel::screen::Outcome::Fetch(fetch) = out {
                    feeds.fetch(fetch);
                }
            }
            // The pollers are threads; give the first fetch a moment to land. The
            // modem's: its focus asks ModemManager for the SIM, the bearer and the
            // cells, and the speed needs two readings a second apart.
            std::thread::sleep(Duration::from_millis(1200));
            feeds.pump(&mut page);
            if page.modem().is_some() {
                std::thread::sleep(Duration::from_millis(1100));
                feeds.pump(&mut page);
            }
            let applying = detail::Applying::No;
            // The two update screens read the build server in a thread. A frame of
            // one saying so is not the frame worth looking at, so this waits for the
            // answer, bounded: a server that is down still gets its frame.
            let loading = |page: &detail::Page| match &page.live {
                Some(detail::Live::Update(u)) => u.loading(),
                Some(detail::Live::Profile(p)) => p.loading() || p.checking_parts(),
                _ => false,
            };
            let until = std::time::Instant::now() + Duration::from_secs(30);
            while loading(&page) && std::time::Instant::now() < until {
                std::thread::sleep(Duration::from_millis(50));
                feeds.pump(&mut page);
            }
            let open = page.live.as_ref().expect("opened above");
            // Ethernet draws cards on its own screen rather than rows.
            if let detail::Live::Ethernet(ifaces) = open {
                screen.set_eth_links(detail::eth_cards(&detail::eth_links(ifaces)));
                screen.set_eth_selected(select.unwrap_or(0));
                screen.set_breadcrumb("> Network > Ethernet".into());
                screen.set_screen(Screen::Ethernet);
            }
            let rows = open.rows(&applying);
            if name.ends_with("-qr") {
                screen.set_detail_qr(
                    open.qr_lines(detail::COMMIT)
                        .and_then(|l| detail::qr_image(&l))
                        .unwrap_or_default(),
                );
                screen.set_detail_buttons(menu::labels(&["", "", "", "", ""]));
            } else {
                screen.set_detail_buttons(menu::labels(
                    &open.buttons(&applying, select.unwrap_or(0)),
                ));
            }
            screen.set_detail_rows(detail::detail_rows(&rows));
            screen.set_detail_selected(open.selected_row());
            screen.set_detail_asides(detail::strings(&open.asides()));
            screen.set_detail_offset(select.unwrap_or(0));
            let (at_start, at_end) = open.chevron_ends();
            screen.set_detail_at_start(at_start);
            screen.set_detail_at_end(at_end);
            // Routing info and 5G Modem live under Network, the rest under
            // Settings, which is what the real breadcrumb derives from the stack.
            let parent = match want {
                menu::Detail::Routing | menu::Detail::Modem | menu::Detail::Ethernet => "Network",
                menu::Detail::Battery => "Settings > Power",
                _ => "Settings > System",
            };
            let leaf = match want {
                menu::Detail::Revisions => {
                    format!("{} > {}", menu::Detail::System.title(), want.title())
                }
                _ => want.title().to_string(),
            };
            let leaf = match &open {
                detail::Live::Modem(m) if m.page != flipper_vmodel::modem::Page::Main => {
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
        let input = flipper_vmodel::keyboard::TextInput::new("Password for cybercats", "");
        let stderr = if name == "passphrase-long" {
            "Warning: password for '802-11-wireless-security.psk' not given in 'passwd-file' \
             and nmcli cannot ask without '--ask' option.\n\
             Error: Connection activation failed: Secrets were required, but not provided.\n"
        } else {
            "Error: 802-11-wireless-security.key-mgmt: property is missing.\n"
        };
        let warning = match name {
            "passphrase-new" => flipper_vmodel::wifi::passphrase_warning("").to_string(),
            _ => flipper_vmodel::wifi::reason(stderr),
        };
        apply_text_input(&screen, &input, &warning, true);
        if name == "passphrase-long" {
            let lines = flipper_ui::font::wrap(
                &flipper_vmodel::wifi::whole(stderr),
                DIALOG_TEXT_W,
                DIALOG_MAX_LINES,
            );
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

    write_frame(&window, path)?;
    eprintln!("wrote {path}");
    Ok(())
}

/// What the window shows, as an 8-bit greyscale PNG at panel resolution.
#[cfg(feature = "slint")]
pub fn write_frame(
    window: &slint::platform::software_renderer::MinimalSoftwareWindow,
    path: &str,
) -> std::io::Result<()> {
    use flipper_ui::slint_render::render_frame;
    use flipper_ui::{PANEL_H, PANEL_W};

    window.request_redraw();
    let frame = render_frame(window).expect("a redraw always paints");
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
        .map_err(std::io::Error::other)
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
