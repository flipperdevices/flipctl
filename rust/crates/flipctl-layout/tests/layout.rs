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
    let f = layout(&screen(), &p, &mut UiState::default());
    let keys = softkeys(&f);
    assert_eq!(keys.len(), 5);
    for ((_, edge, r, _), spec) in keys.iter().zip(&p.frame.keys) {
        assert_eq!(*edge, Edge::Bottom);
        assert_eq!((r.x, r.w), (spec.offset, spec.length));
        assert_eq!(r.bottom(), 144.0);
    }
    // Unbound Escape falls back to Back; Power is always the system's.
    assert_eq!(keys[0].3.as_deref(), Some("Back"));
    assert_eq!(keys[2].3.as_deref(), Some("Power"));
    assert_eq!(keys[3].3, None);
    assert!(f.body.bottom() <= 144.0 - 13.0);
}

#[test]
fn keys_on_the_right_edge_narrow_the_body() {
    let p = profiles::get("color-320x240").unwrap();
    let f = layout(&screen(), &p, &mut UiState::default());
    assert!(softkeys(&f).iter().all(|k| k.1 == Edge::Right && k.2.right() == 320.0));
    assert!(f.body.right() <= 320.0 - 52.0);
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
