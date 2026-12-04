use flipctl_contract::{Action, AppManifest, Data, Node};
use flipctl_engine::sim::Sim;
use flipctl_engine::{Effect, Engine, Tier};

fn manifest(name: &str) -> AppManifest {
    let src = std::fs::read_to_string(format!("{}/../../../examples/apps/{name}.yaml", env!("CARGO_MANIFEST_DIR"))).unwrap();
    AppManifest::parse(&src).unwrap()
}

/// Runs a spawn effect to completion with the simulator.
fn run_sim(e: &mut Engine, fx: Vec<Effect>, steps: usize) {
    for f in fx {
        if let Effect::Spawn { job, args, .. } = f {
            let mut sim = Sim::new(&args, 42).unwrap();
            for _ in 0..steps {
                match sim.step() {
                    Some(lines) => lines.iter().for_each(|l| e.job_line(job, l)),
                    None => break,
                }
            }
            e.job_exit(job, Ok(()));
        }
    }
}

#[test]
fn example_apps_are_valid() {
    for name in ["weather", "wifi", "ble", "ping", "nmap", "dice", "fridge", "dns-block", "rf433"] {
        manifest(name).validate().unwrap();
    }
}

#[test]
fn capabilities_wait_for_the_owner() {
    let mut e = Engine::new();
    assert_eq!(e.register(manifest("weather"), Tier::Ephemeral), Ok(false));
    assert_eq!(e.screen().title.as_deref(), Some("Allow app?"));
    let allow = e.screen().softkeys.run.unwrap().action;
    e.act(&allow);
    assert!(e.app("weather").is_some());
    assert_eq!(e.screen().title.as_deref(), Some("FlipCTL"));
}

#[test]
fn jobs_feed_bound_widgets() {
    let mut e = Engine::new();
    e.register(manifest("weather"), Tier::System).unwrap();
    e.act(&Action::Open("weather".into()));
    e.adjust("freq", 1);
    let fx = e.act(&Action::Run("listen".into()));
    match &fx[0] {
        Effect::Spawn { args, .. } => assert_eq!(args, &["weather", "--freq", "433.93"]),
        other => panic!("{other:?}"),
    }
    run_sim(&mut e, fx, 20);
    let s = e.screen();
    let mut list_len = 0;
    let mut gauge = f64::NAN;
    s.body.walk(&mut |n| match n {
        Node::List(l) => list_len = l.items.value().unwrap().len(),
        Node::Gauge(g) if g.label == "Signal" => gauge = *g.value.value().unwrap(),
        _ => {}
    });
    assert_eq!(list_len, 3, "one row per station");
    assert!(gauge < -40.0 && gauge >= -100.0);
    e.act(&Action::Go("chart".into()));
    let mut series = 0;
    e.screen().body.walk(&mut |n| {
        if let Node::Chart(c) = n {
            if let Data::Value(v) = &c.values {
                series = v.len();
            }
        }
    });
    assert!(series > 0);
}

/// The dns-block example: each row shows a switch from the data, and
/// selecting it runs `toggle` with that row's values in the form.
#[test]
fn rows_toggle_with_their_own_values() {
    let mut e = Engine::new();
    e.register(manifest("dns-block"), Tier::System).unwrap();
    let fx = e.act(&Action::Open("tommy-dns".into()));
    let mut sim = Sim::new(&["dns".to_string()], 1).unwrap();
    sim.set_flag("i.ytimg.com", true);
    let job = match &fx[0] {
        Effect::Spawn { job, .. } => *job,
        other => panic!("{other:?}"),
    };
    for l in sim.step().unwrap() {
        e.job_line(job, &l);
    }
    let mut rows = vec![];
    e.screen().body.walk(&mut |n| {
        if let Node::List(l) = n {
            rows = l.items.value().unwrap().clone();
        }
    });
    assert_eq!(rows.iter().map(|r| (r.label.as_str(), r.toggle)).collect::<Vec<_>>(), [("www.youtube.com", Some(false)), ("i.ytimg.com", Some(true)), ("discord.com", Some(false)), ("gateway.discord.gg", Some(false))]);

    let fx = e.act(rows[1].action.as_ref().unwrap());
    match &fx[..] {
        [Effect::Spawn { command, env, .. }] => {
            assert_eq!(command, "toggle");
            assert_eq!(env, &[("BLOCKED".to_string(), "true".to_string()), ("DOMAIN".to_string(), "i.ytimg.com".to_string())]);
        }
        other => panic!("{other:?}"),
    }
}

/// A pinned app is the root: Back stays in it, and coming back to it does
/// not restart a stream that is still running.
#[test]
fn pinned_apps_keep_back_and_their_streams() {
    let mut e = Engine::new();
    e.register(manifest("fridge"), Tier::System).unwrap_or_default();
    let mut e = Engine::new();
    e.register(manifest("fridge"), Tier::Installed).unwrap();
    e.act(&Action::Confirm("fridge".into()));
    let fx = e.pin("fridge");
    assert!(matches!(&fx[..], [Effect::Spawn { command, .. }] if command == "stats"));
    e.act(&Action::Go("trend".into()));
    e.act(&Action::Back);
    e.act(&Action::Back);
    e.act(&Action::Home);
    assert_eq!(e.current_app(), "fridge");
    assert_eq!(e.screen().title.as_deref(), Some("Fridge"));
    assert!(e.pin("fridge").is_empty(), "the stream is still running");
    let fx = e.remove("fridge").unwrap();
    assert!(matches!(&fx[..], [Effect::Kill { .. }]));
    assert_eq!(e.current_app(), "home");
}
