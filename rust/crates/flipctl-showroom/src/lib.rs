//! The showroom: one engine session drawn by every painter, as a wasm module: one engine session drawn by several viewers.
//!
//! Each viewer is a profile plus its own scroll; focus is shared. Commands run on
//! the simulated radios; handler apps (level 1) are answered by page
//! JavaScript through [`Showroom::take_plugin_requests`] and
//! [`Showroom::plugin_reply`], the same messages a plugin process gets.

use std::collections::{BTreeMap, BTreeSet};

use flipctl_contract::protocol::Reply;
use flipctl_contract::{from_yaml, profiles, Action, AppManifest, FieldKind, Frame, Key, Profile, Screen, SoftkeyRole, Target};
use flipctl_engine::sim::Sim;
use flipctl_engine::{Effect, Engine, JobId, PluginRequest, Tier};
use flipctl_layout::{hit_test, layout, navigate, softkey_action, Hit, Nav, UiState};
use flipctl_painter_lcd as lcd;
use flipctl_painter_tui as tui;
use flipctl_painter_web as web;
use serde_json::json;
use wasm_bindgen::prelude::*;

const APPS: &[(&str, &str)] = &[
    ("weather", include_str!("../../../../examples/apps/weather.yaml")),
    ("wifi-scan", include_str!("../../../../examples/apps/wifi.yaml")),
    ("ble-watch", include_str!("../../../../examples/apps/ble.yaml")),
    ("ping", include_str!("../../../../examples/apps/ping.yaml")),
    ("nmap", include_str!("../../../../examples/apps/nmap.yaml")),
];

/// Apps written as if by an assistant, for the endless-ui page. Not
/// installed at start: the page registers them as a remote client would.
const GENERATED: &[(&str, &str)] = &[
    ("fridge", include_str!("../../../../examples/apps/fridge.yaml")),
    ("tommy-dns", include_str!("../../../../examples/apps/dns-block.yaml")),
    ("rf433", include_str!("../../../../examples/apps/rf433.yaml")),
];

/// There is no shell or network in the browser, so these commands get a
/// simulator that prints what the real pipeline would: (app, command,
/// scenario). Their env vars are passed as `--name value`.
const STAND_INS: &[(&str, &str, &str)] = &[
    ("nmap", "hosts", "nmap-hosts"),
    ("nmap", "ports", "nmap-ports"),
    ("fridge", "stats", "fridge"),
    ("tommy-dns", "lookups", "dns"),
    ("tommy-dns", "toggle", "dns-toggle"),
    ("rf433", "listen", "rf433"),
];

struct Viewer {
    profile: Profile,
    ui: UiState,
    anim: lcd::Animator,
}

struct Running {
    sim: Sim,
    due: f64,
}

#[wasm_bindgen]
pub struct Showroom {
    engine: Engine,
    viewers: BTreeMap<String, Viewer>,
    sims: BTreeMap<JobId, Running>,
    plugin_queue: Vec<serde_json::Value>,
    sources: BTreeMap<String, String>,
    now: f64,
    seed: u64,
    toast: Option<(String, f64)>,
    /// Presses wait for their flash before they act: (due, viewer, what).
    pending: Vec<(f64, String, Nav)>,
    /// The simulated Pi-hole's deny list.
    blocked: BTreeSet<String>,
}

fn key_of(name: &str) -> Option<Key> {
    Some(match name {
        "up" => Key::Up,
        "down" => Key::Down,
        "left" => Key::Left,
        "right" => Key::Right,
        "ok" => Key::Ok,
        "back" => Key::Back,
        _ => return None,
    })
}

fn role_of(name: &str) -> Option<SoftkeyRole> {
    SoftkeyRole::ALL.into_iter().find(|r| r.name().eq_ignore_ascii_case(name))
}

#[wasm_bindgen]
impl Showroom {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Showroom {
        console_error_panic_hook::set_once();
        let mut engine = Engine::new();
        let mut sources = BTreeMap::new();
        for (id, src) in APPS {
            engine.register(AppManifest::parse(src).expect("example app"), Tier::System).expect("example app");
            sources.insert(id.to_string(), src.to_string());
        }
        engine.status = flipctl_contract::SystemStatus { time: "12:00".into(), battery: Some(82), wifi: true, busy: false };
        let viewers = profiles::all().into_iter().map(|p| (p.id.clone(), Viewer { profile: p, ui: UiState::default(), anim: lcd::Animator::new() })).collect();
        Showroom { engine, viewers, sims: BTreeMap::new(), plugin_queue: vec![], sources, now: 0.0, seed: 7, toast: None, pending: vec![], blocked: BTreeSet::new() }
    }

    /// Registers an app from YAML at runtime, as a remote client would. Returns a message.
    pub fn register(&mut self, yaml: &str, tier: &str, source: Option<String>) -> Result<String, String> {
        let m: AppManifest = from_yaml(yaml).map_err(|e| e.to_string())?;
        let id = m.metadata.id.to_string();
        let tier = match tier {
            "system" => Tier::System,
            "installed" => Tier::Installed,
            _ => Tier::Ephemeral,
        };
        let live = self.engine.register(m, tier)?;
        self.sources.insert(id.clone(), source.unwrap_or_else(|| yaml.to_string()));
        Ok(if live { format!("{id} registered") } else { format!("{id} is waiting for approval on the device") })
    }

    pub fn revision(&self) -> f64 {
        self.engine.revision as f64
    }

    /// Sets the status bar clock (`HH:MM`).
    pub fn set_clock(&mut self, time: &str) {
        if self.engine.status.time != time {
            self.engine.status.time = time.to_string();
            self.engine.revision += 1;
        }
    }

    /// Advances simulated jobs and pending presses to `now_ms`.
    pub fn tick(&mut self, now_ms: f64) {
        self.now = now_ms;
        let due: Vec<_> = {
            let (due, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut self.pending).into_iter().partition(|(t, ..)| *t <= now_ms);
            self.pending = rest;
            due
        };
        for (_, viewer, nav) in due {
            self.apply(&viewer, nav);
        }
        let mut done = vec![];
        for (id, r) in self.sims.iter_mut() {
            while r.due <= now_ms {
                match r.sim.step() {
                    Some(lines) => {
                        for l in lines {
                            self.engine.job_line(*id, &l);
                        }
                        r.due += r.sim.interval_ms() as f64;
                    }
                    None => {
                        done.push(*id);
                        break;
                    }
                }
            }
        }
        for id in done {
            self.sims.remove(&id);
            self.engine.job_exit(id, Ok(()));
        }
        if let Some(t) = self.engine.take_toast() {
            self.toast = Some((t, now_ms + 2200.0));
            self.engine.revision += 1;
        }
        if matches!(&self.toast, Some((_, until)) if *until < now_ms) {
            self.toast = None;
            self.engine.revision += 1;
        }
    }

    pub fn toast(&self) -> Option<String> {
        self.toast.as_ref().map(|t| t.0.clone())
    }

    fn run(&mut self, fx: Vec<Effect>) {
        for f in fx {
            match f {
                Effect::Spawn { job, app, command, exec, args, env, .. } => {
                    self.seed = self.seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                    let (exec, args) = match STAND_INS.iter().find(|(a, c, _)| *a == app && *c == command) {
                        Some((.., scenario)) => {
                            let mut a = vec![scenario.to_string()];
                            for (k, v) in &env {
                                a.push(format!("--{}", k.to_ascii_lowercase()));
                                a.push(v.clone());
                            }
                            ("flipctl-sim".to_string(), a)
                        }
                        None => (exec, args),
                    };
                    if args.first().map(String::as_str) == Some("dns-toggle") {
                        self.toggle_block(&args);
                        self.engine.job_exit(job, Ok(()));
                        continue;
                    }
                    match (exec.as_str(), Sim::new(&args, self.seed >> 11)) {
                        ("flipctl-sim", Some(mut sim)) => {
                            for d in &self.blocked {
                                sim.set_flag(d, true);
                            }
                            self.sims.insert(job, Running { sim, due: self.now + 120.0 });
                        }
                        _ => self.engine.job_exit(job, Err(format!("{exec} is not available in the browser"))),
                    }
                }
                Effect::Kill { job } => {
                    self.sims.remove(&job);
                }
                Effect::Plugin { app, request } => {
                    let (method, params) = match request {
                        PluginRequest::Render(r) => ("render", serde_json::to_value(r)),
                        PluginRequest::Call(c) => ("call", serde_json::to_value(c)),
                        PluginRequest::Input(i) => ("input", serde_json::to_value(i)),
                    };
                    self.plugin_queue.push(json!({"app": app, "method": method, "params": params.unwrap_or_default()}));
                }
            }
        }
    }

    /// The stand-in for the Pi-hole toggle: flip the domain, then have any
    /// running poll report right away, as the next real poll would.
    fn toggle_block(&mut self, args: &[String]) {
        let arg = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned().unwrap_or_default();
        let (domain, was) = (arg("--domain"), arg("--blocked") == "true");
        if domain.is_empty() {
            return;
        }
        if was {
            self.blocked.remove(&domain);
        } else {
            self.blocked.insert(domain.clone());
        }
        for r in self.sims.values_mut().filter(|r| r.sim.kind() == "dns") {
            r.sim.set_flag(&domain, !was);
            r.due = r.due.min(self.now + 60.0);
        }
    }

    /// The YAML of a generated app (see `GENERATED`), for the page to show
    /// and register.
    pub fn generated(&self, id: &str) -> Option<String> {
        GENERATED.iter().find(|(i, _)| *i == id).map(|(_, y)| y.to_string())
    }

    /// Shows only this app: its entry screen becomes the root, so Back stops
    /// there. Its screen command starts unless it is already running.
    pub fn pin(&mut self, id: &str) {
        let fx = self.engine.pin(id);
        self.run(fx);
        for v in self.viewers.values_mut() {
            v.ui = UiState::default();
        }
        self.engine.revision += 1;
    }

    /// Uninstalls a runtime app and stops its commands.
    pub fn remove(&mut self, id: &str) -> Result<(), String> {
        let fx = self.engine.remove(id)?;
        self.run(fx);
        Ok(())
    }

    /// A pointer press on an LCD at (x, y) in screen pixels: a soft key's
    /// label presses that key; a row or field is focused, then activated.
    pub fn tap(&mut self, viewer: &str, x: f32, y: f32) {
        let Some((_, f)) = self.frame(viewer) else { return };
        match hit_test(&f, x, y) {
            Some(Hit::Softkey(role)) => self.softkey(viewer, role.name()),
            Some(Hit::Focusable(i)) => {
                let key = f.focus_order[i].key.clone();
                if let Some(v) = self.viewers.get_mut(viewer) {
                    v.ui.focus = Some(key);
                }
                self.key(viewer, "ok");
            }
            None => {}
        }
    }

    /// Whether an app is installed and allowed (not waiting for approval).
    pub fn has_app(&self, id: &str) -> bool {
        self.engine.app(id).is_some()
    }

    /// Whether a registration is waiting for the owner.
    pub fn awaiting_approval(&self) -> bool {
        !self.engine.pending().is_empty()
    }

    /// Pending level 1 requests as a JSON array of `{app, method, params}`.
    pub fn take_plugin_requests(&mut self) -> String {
        serde_json::to_string(&std::mem::take(&mut self.plugin_queue)).unwrap_or_else(|_| "[]".into())
    }

    /// A plugin's JSON reply (`{screen?, toast?}`).
    pub fn plugin_reply(&mut self, app: &str, reply: &str) -> Result<(), String> {
        let r: Reply = serde_json::from_str(reply).map_err(|e| e.to_string())?;
        self.engine.plugin_reply(app, r);
        Ok(())
    }

    fn frame(&mut self, viewer: &str) -> Option<(Screen, Frame)> {
        let screen = self.engine.screen();
        let v = self.viewers.get_mut(viewer)?;
        let f = layout(&screen, &v.profile, &mut v.ui);
        Some((screen, f))
    }

    pub fn act(&mut self, action_json: &str) -> Result<(), String> {
        let a: Action = serde_json::from_str(action_json).map_err(|e| e.to_string())?;
        self.apply("", Nav::Activate(Target::Action(a)));
        Ok(())
    }

    /// A D-pad / keyboard key on one viewer.
    pub fn key(&mut self, viewer: &str, key: &str) {
        let Some(k) = key_of(key) else { return };
        let Some((_, f)) = self.frame(viewer) else { return };
        let v = self.viewers.get_mut(viewer).unwrap();
        let nav = navigate(&f, &mut v.ui, k);
        if let Nav::Activate(_) = nav {
            // Flash the pressed item, then act.
            v.anim.press(lcd::Press::Focus, self.now);
            self.later(viewer, nav);
            return;
        }
        self.apply(viewer, nav);
    }

    fn later(&mut self, viewer: &str, nav: Nav) {
        self.pending.push((self.now + lcd::anim::PRESS_MS, viewer.to_string(), nav));
        self.engine.revision += 1;
    }

    fn apply(&mut self, viewer: &str, nav: Nav) {
        let before = self.engine.location();
        match nav {
            Nav::None => return,
            Nav::Moved => {}
            Nav::Back => {
                let fx = self.engine.act(&Action::Back);
                self.run(fx);
            }
            Nav::Activate(Target::Action(a)) => {
                let fx = self.engine.act(&a);
                self.run(fx);
            }
            Nav::Activate(Target::Field { id, field }) => match field {
                FieldKind::Text => {}
                _ => self.engine.adjust(&id, 1),
            },
            Nav::Activate(Target::Surface { .. }) => {}
            Nav::Adjust { id, delta } => self.engine.adjust(&id, delta),
            Nav::Surface { id, key } => {
                let fx = self.engine.surface_key(&id, key);
                self.run(fx);
            }
        }
        // A new screen starts at the top with default focus everywhere.
        if self.engine.location() != before {
            for v in self.viewers.values_mut() {
                v.ui = UiState::default();
            }
        }
        // One session, one selection: focus moved on any display shows on
        // all of them (focus keys are the same on every profile).
        if let Some(focus) = self.viewers.get(viewer).map(|v| v.ui.focus.clone()) {
            for v in self.viewers.values_mut() {
                v.ui.focus = focus.clone();
            }
        }
        self.engine.revision += 1;
    }

    /// A soft key (by role name) on one viewer.
    pub fn softkey(&mut self, viewer: &str, role: &str) {
        let Some(r) = role_of(role) else { return };
        let screen = self.engine.screen();
        let action = match softkey_action(&screen, r) {
            Some(a) => a,
            None if r == SoftkeyRole::Escape => Action::Back,
            None => return,
        };
        if let Some(v) = self.viewers.get_mut(viewer) {
            v.anim.press(lcd::Press::Softkey(r), self.now);
        }
        self.later(viewer, Nav::Activate(Target::Action(action)));
    }

    /// A click on a focusable item (`data-focus`) in the web viewer.
    pub fn click(&mut self, viewer: &str, index: usize, step: i32) {
        let Some((_, f)) = self.frame(viewer) else { return };
        let Some(target) = f.focus_order.get(index) else { return };
        let (key, target) = (target.key.clone(), target.target.clone());
        self.viewers.get_mut(viewer).unwrap().ui.focus = Some(key);
        let nav = match (&target, step) {
            (Target::Field { id, .. }, s) if s != 0 => Nav::Adjust { id: id.clone(), delta: s },
            _ => Nav::Activate(target),
        };
        self.apply(viewer, nav);
    }

    /// Scrolls a viewer's body by `dy` screen units (mouse wheel).
    pub fn scroll(&mut self, viewer: &str, dy: f32) {
        if let Some(v) = self.viewers.get_mut(viewer) {
            v.ui.scroll = (v.ui.scroll + dy).max(0.0);
            self.engine.revision += 1;
        }
    }

    pub fn set_field(&mut self, id: &str, value: String) {
        self.engine.set_field(id, value);
    }

    /// Resizes the web viewer to its panel.
    pub fn resize(&mut self, viewer: &str, w: f32, h: f32) {
        if let Some(v) = self.viewers.get_mut(viewer) {
            let p = &mut v.profile;
            let dw = w - p.screen.width;
            p.screen.width = w;
            p.screen.height = h;
            for k in &mut p.frame.keys {
                // The web profile right-aligns its keys in the title band.
                if viewer == "web" {
                    k.offset += dw;
                }
            }
            self.engine.revision += 1;
        }
    }

    /// The LCD viewer's pixels as RGBA, tinted like the backlight, at the
    /// current moment of its animations. Call every animation frame.
    pub fn lcd(&mut self, viewer: &str) -> Vec<u8> {
        let Some((_, f)) = self.frame(viewer) else { return vec![] };
        let (loc, now, toast) = (self.engine.location(), self.now, self.toast.as_ref().map(|t| t.0.clone()));
        let v = self.viewers.get_mut(viewer).unwrap();
        let mut anim = v.anim.frame(&loc, &f, now);
        anim.toast = toast;
        lcd::to_rgba(&lcd::paint_at(&f, &v.profile, &anim))
    }

    pub fn width(&self, viewer: &str) -> u32 {
        self.viewers.get(viewer).map(|v| v.profile.screen.width as u32).unwrap_or(0)
    }

    pub fn height(&self, viewer: &str) -> u32 {
        self.viewers.get(viewer).map(|v| v.profile.screen.height as u32).unwrap_or(0)
    }

    pub fn terminal(&mut self, viewer: &str) -> String {
        let Some((_, f)) = self.frame(viewer) else { return String::new() };
        tui::to_html(&tui::paint(&f))
    }

    pub fn web(&mut self, viewer: &str) -> String {
        let Some((_, f)) = self.frame(viewer) else { return String::new() };
        web::paint(&f)
    }

    /// The laid-out frame (contract B) as JSON.
    pub fn frame_json(&mut self, viewer: &str) -> String {
        self.frame(viewer).map(|(_, f)| serde_json::to_string_pretty(&f).unwrap_or_default()).unwrap_or_default()
    }

    /// The resolved screen document (contract A) as JSON.
    pub fn screen_json(&self) -> String {
        serde_json::to_string_pretty(&self.engine.screen()).unwrap_or_default()
    }

    /// The source of the app on screen (YAML or plugin code).
    pub fn source(&self) -> String {
        let app = self.engine.current_app();
        self.sources.get(app).cloned().unwrap_or_else(|| "# The launcher is built by the engine from the registered apps.".into())
    }

    pub fn current_app(&self) -> String {
        self.engine.current_app().to_string()
    }

    /// Profiles as JSON, for the page's labels.
    pub fn profiles(&self) -> String {
        serde_json::to_string(&self.viewers.values().map(|v| &v.profile).collect::<Vec<_>>()).unwrap_or_default()
    }
}

impl Default for Showroom {
    fn default() -> Self {
        Self::new()
    }
}
