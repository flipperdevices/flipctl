//! Copying the boot menu, the idle screen, Wi-Fi and the status bar onto Root.

use crate::{demo, wifi};

/// Hand the boot menu's view to Slint.
///
/// The menu decided all of this; what is left here is the mapping onto Root's own
/// generated types, which the boot menu image cannot share because its components
/// are its own.
pub(crate) fn apply_boot(screen: &flipper_ui::ui::Root, menu: &flipper_ui::boot_menu::BootMenu) {
    let view = menu.view();

    let rows: Vec<flipper_ui::ui::BootRow> = view
        .rows
        .iter()
        .map(|r| flipper_ui::ui::BootRow {
            label: r.label.as_str().into(),
            status: r.status.as_str().into(),
            icon: r.icon,
            icon_w: r.icon_w,
            icon_h: r.icon_h,
            auto: r.auto,
            medium: r.medium,
        })
        .collect();
    screen.set_boot_rows(slint::ModelRc::new(slint::VecModel::from(rows)));
    screen.set_boot_selected(view.selected);
    screen.set_boot_scroll(view.scroll);
    screen.set_boot_countdown(view.countdown);
    screen.set_boot_remaining(view.remaining);
    screen.set_boot_loading(view.loading);
    screen.set_boot_spin_frame(view.spin_frame);
    screen.set_boot_buttons(demo::labels(&view.buttons));

    screen.set_boot_popup_open(view.popup_open);
    screen.set_boot_popup_title(view.popup_title.as_str().into());
    screen.set_boot_popup_icon(view.popup_icon);
    // The popup header uses the larger 14x14 icons, not the row's.
    screen.set_boot_popup_icon_w(14.0);
    screen.set_boot_popup_icon_h(14.0);
    screen.set_boot_popup_size_number(view.size_num.as_str().into());
    screen.set_boot_popup_size_unit(view.size_unit.as_str().into());
    screen.set_boot_popup_show_size(view.show_size);
    screen.set_boot_popup_size_slot_w(view.size_slot_w);
    screen.set_boot_popup_w(view.popup_w);
    screen.set_boot_popup_body_h(view.popup_body_h);
    screen.set_boot_popup_scroll_total(view.popup_scroll_total);
    screen.set_boot_popup_scroll_visible(view.popup_scroll_visible);
    screen.set_boot_popup_scroll_offset(view.popup_scroll_offset);
    let lines: Vec<flipper_ui::ui::BootPopupRow> = view
        .popup_lines
        .iter()
        .map(|l| flipper_ui::ui::BootPopupRow {
            kind: l.kind,
            y: l.y,
            text: l.text.as_str().into(),
            selected: l.selected,
            heart: l.heart,
            at_start: l.at_start,
            at_end: l.at_end,
            value: l.value.as_str().into(),
        })
        .collect();
    screen.set_boot_popup_rows(slint::ModelRc::new(slint::VecModel::from(lines)));
    let message: Vec<slint::SharedString> =
        view.popup_message.iter().map(|m| m.as_str().into()).collect();
    screen.set_boot_popup_message(slint::ModelRc::new(slint::VecModel::from(message)));
    screen.set_boot_popup_hint(view.popup_button.as_str().into());
}

/// Put the Desktop animation on the idle screen, or take it away.
pub(crate) fn show_idle_anim(screen: &flipper_ui::ui::Root, on: bool) {
    let a = &flipper_ui::anim::LINUX_HOME_SCREEN_ANIMATION;
    screen.set_idle_anim(on);
    screen.set_idle_anim_x(a.x);
    screen.set_idle_anim_y(a.y);
    screen.set_idle_anim_w(a.w);
    screen.set_idle_anim_h(a.h);
}

/// Copy the idle screen's own fields across, with the address list scrolled to
/// `scroll` lines, and return where it ended up once clamped.
pub(crate) fn apply_idle(
    screen: &flipper_ui::ui::Root,
    idle: &flipper_ui::status::Idle,
    scroll: usize,
) -> usize {
    const UNKNOWN: i32 = -32768;
    screen.set_battery_temp(idle.battery_temp.unwrap_or(UNKNOWN));
    screen.set_cpu_temp(idle.cpu_temp.unwrap_or(UNKNOWN));
    screen.set_power_mw(idle.power_mw.unwrap_or(UNKNOWN));
    screen.set_hostname(idle.hostname.as_str().into());
    screen.set_profile(idle.profile.as_str().into());
    // No profiles on this machine means no row for one, and the rest moves up.
    screen.set_has_profile(flipper_ui::boot::available());
    // Desktop Computer has the animated computer and Basic the dolphin, both with the
    // widgets; every other profile keeps the readouts and the address list.
    let kind = flipper_ui::boot::icon_key(&idle.profile, "");
    show_idle_anim(screen, kind == "desktop");
    screen.set_idle_mascot(kind == "basic");
    screen.set_idle_classic(!matches!(kind, "desktop" | "basic"));
    // Clamped here as well as on a key: a cable coming out shortens the list, and a
    // window left past the end drew every line invisible and an empty screen.
    let lines = flipper_ui::idle::idle_lines(&idle.links);
    let scroll = scroll.min(flipper_ui::idle::idle_scroll_max(&lines, screen.get_links_h() as i32));
    screen.set_link_offset(lines.get(scroll).map_or(0.0, |l| l.y as f32));
    screen.set_links(slint::ModelRc::new(slint::VecModel::from(
        lines
            .iter()
            .map(|l| flipper_ui::ui::IdleLine {
                name: l.name.as_str().into(),
                label: l.label.into(),
                value: l.value.as_str().into(),
                y: l.y as f32,
            })
            .collect::<Vec<_>>(),
    )));
    scroll
}

/// Copy a status reading into the screen's properties.
/// Hand the Wi-Fi page, and whichever modal is over it, to the window.
///
/// Every modal is sized around its own content, so this is where the measuring
/// happens: how many rows fit, how wide the longest name is, how tall the settings
/// came out. The Slint side is given coordinates.
pub(crate) fn apply_wifi(
    screen: &flipper_ui::ui::Root,
    net: &flipper_ui::net::Net,
    selected: i32,
    modal: &wifi::Modal,
    live: Option<&wifi::Live>,
    spin: i32,
    toast: &str,
    busy: bool,
    pressed: i32,
) {
    use flipper_ui::theme::metric as m;

    let page = wifi::page_rows(net);
    screen.set_wifi_rows(wifi::row_model(&page));
    screen.set_wifi_selected(selected.clamp(0, (page.len() as i32 - 1).max(0)));
    screen.set_wifi_modal_spin_frame(spin);
    screen.set_wifi_modal_toast(toast.into());
    screen.set_wifi_modal_busy(busy);
    screen.set_wifi_modal_pressed(pressed);
    // Only the visible list carries a signal column and only the saved list drills
    // in, so both are off unless the modal that wants them is the one open.
    screen.set_wifi_modal_signal(false);
    screen.set_wifi_modal_chevron(false);
    screen.set_wifi_modal_loading(false);
    screen.set_wifi_modal_placeholder(Default::default());
    screen.set_wifi_modal_placeholder_centred(false);

    let place = |l: &wifi::Layout| {
        screen.set_wifi_modal_x(l.frame_x as f32);
        screen.set_wifi_modal_w(l.frame_w as f32);
        screen.set_wifi_modal_y(l.frame_y as f32);
        screen.set_wifi_modal_h(l.frame_h as f32);
        screen.set_wifi_modal_inner_top(l.inner_top as f32);
        screen.set_wifi_modal_inner_h(l.inner_h as f32);
    };

    match modal {
        wifi::Modal::None => screen.set_wifi_overlay(0),

        wifi::Modal::Visible(list) => {
            let scan = live.map(|l| l.scan.get()).unwrap_or_default();
            let count = scan.networks.len() as i32;
            let layout = wifi::visible_layout(scan.ready, count);
            let needs_scroll = count > layout.visible;
            // The last row of the viewport, which is the one that gets no rule
            // under it.
            let last = list.scroll + layout.visible - 1;
            screen.set_wifi_net_rows(wifi::net_model(&wifi::visible_rows(
                &scan.networks,
                layout.row_w(needs_scroll),
                last,
            )));
            screen.set_wifi_modal_tab(wifi::VISIBLE_TAB.into());
            screen.set_wifi_modal_signal(true);
            // Waiting for the sweep, which is not the same as its having come back
            // with nothing: the spinner says one and the placeholder the other.
            screen.set_wifi_modal_loading(!scan.ready);
            if scan.ready && count == 0 {
                screen.set_wifi_modal_placeholder("No networks".into());
                screen.set_wifi_modal_placeholder_centred(true);
            }
            screen.set_wifi_modal_selected(list.selected.clamp(0, (count - 1).max(0)));
            screen.set_wifi_modal_offset((list.scroll * m::WIFI_ROW_PITCH) as f32);
            // This list is the one that can index by rows, since its frame is sized
            // to a whole number of them.
            screen.set_wifi_modal_bar_total(count);
            screen.set_wifi_modal_bar_visible(layout.visible);
            screen.set_wifi_modal_bar_offset(list.scroll);
            place(&layout);
            screen.set_wifi_overlay(1);
        }

        wifi::Modal::Saved(list) => {
            let saved = live.and_then(|l| l.saved.get());
            let names = wifi::saved_names(saved.as_deref().unwrap_or_default());
            let count = names.len() as i32;
            let layout = wifi::saved_layout(&names);
            let content = wifi::saved_content_h(count);
            let needs_scroll = content > layout.inner_h;
            screen.set_wifi_net_rows(wifi::net_model(&wifi::saved_rows(
                &names,
                layout.row_w(needs_scroll),
            )));
            screen.set_wifi_modal_tab(wifi::SAVED_TAB.into());
            screen.set_wifi_modal_chevron(true);
            screen.set_wifi_modal_placeholder(match &saved {
                // Nobody has looked yet, which reads differently from having looked
                // and found none.
                None => "Loading..".into(),
                Some(_) if count == 0 => "No saved networks".into(),
                Some(_) => Default::default(),
            });
            screen.set_wifi_modal_selected(list.selected.clamp(0, (count - 1).max(0)));
            screen.set_wifi_modal_offset(list.scroll as f32);
            screen.set_wifi_modal_bar_total(content);
            screen.set_wifi_modal_bar_visible(layout.inner_h);
            screen.set_wifi_modal_bar_offset(list.scroll);
            place(&layout);
            screen.set_wifi_overlay(1);
        }

        wifi::Modal::Details(d) => {
            let mut view = d.view();
            let layout = wifi::detail_layout(view.content_h);
            let needs_scroll = view.content_h > layout.inner_h;
            wifi::fit_password(&mut view.rows, layout.row_w(needs_scroll));
            screen.set_wifi_detail_rows(wifi::detail_model(&view.rows));
            screen.set_wifi_modal_tab(d.title.as_str().into());
            screen.set_wifi_modal_selected(d.selected);
            screen.set_wifi_modal_offset(d.scroll as f32);
            screen.set_wifi_modal_bar_total(view.content_h);
            screen.set_wifi_modal_bar_visible(layout.inner_h);
            screen.set_wifi_modal_bar_offset(d.scroll);
            place(&layout);
            screen.set_wifi_overlay(2);
        }
    }
}

pub(crate) fn apply_status(screen: &flipper_ui::ui::Root, s: flipper_ui::Status) {
    use flipper_ui::Ethernet;
    use slint::ComponentHandle;
    let _ = screen.as_weak();
    screen.set_battery(s.battery);
    screen.set_charging(s.charging);
    screen.set_wifi_connected(s.wifi_connected);
    screen.set_wifi_quality(s.wifi_quality);
    screen.set_ethernet(match s.ethernet {
        Ethernet::Down => 0,
        Ethernet::Real => 1,
        Ethernet::Usb => 2,
    });
    screen.set_modem_available(s.modem_available);
    screen.set_access_tech(s.access_tech.into());
    screen.set_modem_quality(s.modem_quality);
}
