use flipctl_contract::profile::Edge;
use flipctl_contract::{from_yaml, profiles, ItemKind, Key, Screen, SoftkeyRole};
use flipctl_layout::{layout, navigate, Nav, UiState};

const WEATHER: &str = include_str!("../../../../examples/screens/weather.yaml");

fn screen() -> Screen {
    from_yaml(WEATHER).unwrap()
}

fn softkeys(f: &flipctl_contract::Frame) -> Vec<(SoftkeyRole, Edge, flipctl_contract::Rect, Option<String>)> {
    f.items
        .iter()
        .filter_map(|i| match &i.kind {
            ItemKind::Softkey { role, edge, label, .. } => Some((*role, *edge, i.rect, label.clone())),
            _ => None,
        })
        .collect()
}

#[test]
fn flipper_one_keys_sit_above_the_hardware_buttons() {
    let p = profiles::get("flipper-one").unwrap();
    let s = screen();
    let f = layout(&s, &p, &mut UiState::default());
    let keys = softkeys(&f);
    // Quiet keys: only what the screen binds, each over its own button.
    assert_eq!(keys.len(), s.softkeys.view.iter().chain(&s.softkeys.edit).chain(&s.softkeys.run).count());
    for (role, edge, r, label) in &keys {
        let spec = p.frame.keys.iter().find(|k| k.role == *role).unwrap();
        assert_eq!(*edge, Edge::Bottom);
        assert_eq!((r.x, r.w), (spec.offset, spec.length));
        assert_eq!(r.bottom(), 144.0);
        assert!(label.is_some());
    }
    assert!(!keys.iter().any(|k| k.0 == SoftkeyRole::Power || k.0 == SoftkeyRole::Escape));
    // The status bar sits above the title.
    assert!(matches!(f.items[0].kind, ItemKind::StatusBar { .. }));
    assert!(f.body.bottom() <= 144.0 - 14.0);
}

#[test]
fn unbound_escape_reads_back_on_panels_without_quiet_keys() {
    let p = profiles::get("portrait-144x256").unwrap();
    let keys = softkeys(&layout(&screen(), &p, &mut UiState::default()));
    assert_eq!(keys[0].0, SoftkeyRole::Escape);
    assert_eq!(keys[0].3.as_deref(), Some("Back"));
}

#[test]
fn fullscreen_hides_the_status_bar() {
    let p = profiles::get("flipper-one").unwrap();
    let mut s = screen();
    s.fullscreen = true;
    let f = layout(&s, &p, &mut UiState::default());
    assert!(!f.items.iter().any(|i| matches!(i.kind, ItemKind::StatusBar { .. })));
    assert!(f.items.iter().any(|i| matches!(i.kind, ItemKind::TitleBar { .. }) && i.rect.y == 0.0));
}

#[test]
fn keys_on_the_right_edge_narrow_the_body() {
    let p = profiles::get("color-320x240").unwrap();
    let f = layout(&screen(), &p, &mut UiState::default());
    assert!(softkeys(&f).iter().all(|k| k.1 == Edge::Right && k.2.right() == 320.0));
    assert!(f.body.right() <= 320.0 - 46.0);
    assert!(f.body.bottom() > 230.0);
}

#[test]
fn web_keys_collapse_into_the_title_band() {
    let p = profiles::get("web").unwrap();
    let f = layout(&screen(), &p, &mut UiState::default());
    let keys = softkeys(&f);
    let roles: Vec<_> = keys.iter().map(|k| k.0).collect();
    assert_eq!(roles, [SoftkeyRole::Escape, SoftkeyRole::View, SoftkeyRole::Run]);
    assert!(keys.iter().all(|k| k.1 == Edge::Top && k.2.y == 0.0));
}

#[test]
fn rows_wrap_on_narrow_screens() {
    let gauge_rows = |id: &str| {
        let f = layout(&screen(), &profiles::get(id).unwrap(), &mut UiState::default());
        let mut ys: Vec<f32> = f.items.iter().filter(|i| matches!(i.kind, ItemKind::Gauge { .. })).map(|i| i.rect.y).collect();
        ys.dedup();
        ys.len()
    };
    assert_eq!(gauge_rows("flipper-one"), 1);
    assert_eq!(gauge_rows("portrait-144x256"), 2);
}

#[test]
fn focus_walks_the_document_and_activates() {
    let p = profiles::get("flipper-one").unwrap();
    let s = screen();
    let mut ui = UiState::default();
    let f = layout(&s, &p, &mut ui);
    assert_eq!(f.focus_order.len(), 3); // two actionable rows + the frequency field
    assert_eq!(navigate(&f, &mut ui, Key::Down), Nav::Moved);
    let f = layout(&s, &p, &mut ui);
    assert_eq!(f.focused, Some(1));
    assert!(matches!(navigate(&f, &mut ui, Key::Ok), Nav::Activate(_)));
}

#[test]
fn every_profile_keeps_items_on_screen() {
    for p in profiles::all() {
        let f = layout(&screen(), &p, &mut UiState::default());
        for i in &f.items {
            assert!(i.rect.x >= 0.0 && i.rect.right() <= f.width + 0.5, "{}: {:?}", p.id, i);
            if !i.in_body {
                assert!(i.rect.bottom() <= f.height + 0.5, "{}: {:?}", p.id, i);
            }
        }
    }
}

/// A list with nothing to select scrolls one row per press, not a sliver.
#[test]
fn read_only_lists_scroll_a_row_at_a_time() {
    let s: Screen = from_yaml(
        r#"
title: Stats
body:
  type: list
  items: [{label: a}, {label: b}, {label: c}, {label: d}, {label: e}, {label: f}, {label: g}, {label: h}, {label: i}, {label: j}]
"#,
    )
    .unwrap();
    let p = profiles::get("flipper-one").unwrap();
    let mut ui = UiState::default();
    let f = layout(&s, &p, &mut ui);
    assert!(f.focus_order.is_empty());
    let row_h = f.items.iter().find(|i| matches!(i.kind, ItemKind::Row { .. })).unwrap().rect.h;
    assert_eq!(navigate(&f, &mut ui, Key::Down), Nav::Moved);
    let f = layout(&s, &p, &mut ui);
    // The first row that was cut off at the bottom is now fully in view.
    let rows: Vec<_> = f.items.iter().filter(|i| matches!(i.kind, ItemKind::Row { .. })).collect();
    let last_visible = rows.iter().rfind(|r| r.rect.bottom() <= f.body.bottom() + 0.5).unwrap();
    assert!(ui.scroll >= row_h - 1.0 && ui.scroll <= row_h * 1.5, "scrolled {} for rows of {row_h}", ui.scroll);
    assert!((last_visible.rect.bottom() - f.body.bottom()).abs() < 0.5);
}
